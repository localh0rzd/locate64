//! Following a Hit link (web-ui-polish/06): the route decision, the Query
//! that matches exactly one Hit, and the search window opening on it.
use crate::common::*;
use locate64_core::search_window::{
    Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{HitLink, HitLinkAccess, HitLinkRoute, Query};

// ---- parsing the address ----

#[test]
fn a_link_carries_the_database_and_the_published_path() {
    let link = HitLink::parse("db=media&path=%2Fsrv%2Fa.txt").unwrap();
    assert_eq!(link.database(), "media");
    assert_eq!(link.published_path(), "/srv/a.txt");
}

#[test]
fn a_path_with_spaces_hash_percent_and_non_ascii_comes_back_whole() {
    // encodeURIComponent of "/srv/a b/#1 100%/Übung.txt"
    let link =
        HitLink::parse("?db=media&path=%2Fsrv%2Fa%20b%2F%231%20100%25%2F%C3%9Cbung.txt").unwrap();
    assert_eq!(link.published_path(), "/srv/a b/#1 100%/Übung.txt");
}

#[test]
fn a_plus_in_the_address_is_a_space_as_in_any_query_string() {
    let link = HitLink::parse("db=media&path=%2Fa+b").unwrap();
    assert_eq!(link.published_path(), "/a b");
}

#[test]
fn parameter_order_and_unknown_parameters_do_not_matter() {
    let link = HitLink::parse("x=1&path=%2Fa&db=m").unwrap();
    assert_eq!((link.database(), link.published_path()), ("m", "/a"));
}

#[test]
fn a_link_missing_a_parameter_or_repeating_one_or_badly_encoded_is_no_link() {
    for bad in [
        "",
        "db=media",
        "path=%2Fa",
        "db=&path=%2Fa",
        "db=m&path=",
        "db=m&db=n&path=%2Fa",
        "db=m&path=%2Fa&path=%2Fb",
        "db=m&path=%ZZ",
        "db=m&path=%E9",
        "db=m&path=%2",
    ] {
        assert_eq!(HitLink::parse(bad), None, "{bad:?}");
    }
}

// ---- the Query that matches exactly that Hit ----

fn matches(query: &str, paths: &[&str]) -> Vec<String> {
    let index = index_of(paths.iter().map(|p| file(p, 1, 1)));
    index
        .search(&Query::parse(query).unwrap())
        .iter()
        .map(|h| h.published_path().to_string())
        .collect()
}

#[test]
fn the_query_matches_that_hit_and_no_other() {
    let wanted = "/srv/a b/#1 100%/Übung (v2).txt";
    let others = [
        wanted,
        "/srv/a b/#1 100%/Übung (v2).txt.bak",
        "/x/srv/a b/#1 100%/Übung (v2).txt",
        "/srv/a b/#1 100%/Übung (v2)xtxt",
        "/srv/a b/#1 100%/übung (v2).txt",
        "/srv/a b/#1 100%/Übung (v2).txt/inner",
    ];
    let link = HitLink::new("media", wanted);
    assert_eq!(matches(&link.exact_query(), &others), [wanted]);
}

#[test]
fn the_query_survives_quotes_and_backslashes_in_the_path() {
    let wanted = r#"/srv/say "hi"\now.txt"#;
    let link = HitLink::new("media", wanted);
    assert_eq!(
        matches(&link.exact_query(), &[wanted, "/srv/say hi"]),
        [wanted]
    );
}

// ---- the route ----

fn route(access: HitLinkAccess, databases: &[&str]) -> HitLinkRoute {
    HitLink::new("media", "/a").route(access, databases)
}

#[test]
fn a_user_who_sees_the_database_goes_straight_to_the_hit() {
    assert_eq!(
        route(HitLinkAccess::User, &["docs", "media"]),
        HitLinkRoute::Open
    );
}

#[test]
fn a_guest_who_sees_the_database_goes_straight_to_the_hit() {
    assert_eq!(route(HitLinkAccess::Guest, &["media"]), HitLinkRoute::Open);
}

#[test]
fn a_guest_who_cannot_see_the_database_signs_in_even_when_other_databases_show() {
    assert_eq!(route(HitLinkAccess::Guest, &["docs"]), HitLinkRoute::SignIn);
    assert_eq!(route(HitLinkAccess::Guest, &[]), HitLinkRoute::SignIn);
}

#[test]
fn nobody_signed_in_and_no_guest_access_signs_in() {
    assert_eq!(route(HitLinkAccess::SignedOut, &[]), HitLinkRoute::SignIn);
}

#[test]
fn a_user_without_permission_and_a_database_that_does_not_exist_get_the_same_answer() {
    // the Databases list holds what the User may see: both are just absent
    assert_eq!(route(HitLinkAccess::User, &["docs"]), HitLinkRoute::Gone);
    assert_eq!(route(HitLinkAccess::User, &[]), HitLinkRoute::Gone);
}

#[test]
fn following_an_address_gives_the_link_and_its_route() {
    let followed = HitLink::follow("db=media&path=%2Fa", HitLinkAccess::User, &["media"]);
    assert_eq!(followed.link, Some(HitLink::new("media", "/a")));
    assert_eq!(followed.route, HitLinkRoute::Open);
}

#[test]
fn an_address_that_is_no_link_is_gone_for_a_viewer_and_sign_in_for_nobody() {
    for (access, wanted) in [
        (HitLinkAccess::User, HitLinkRoute::Gone),
        (HitLinkAccess::Guest, HitLinkRoute::Gone),
        (HitLinkAccess::SignedOut, HitLinkRoute::SignIn),
    ] {
        let followed = HitLink::follow("db=media", access, &["media"]);
        assert_eq!((followed.link, followed.route), (None, wanted));
    }
}

// ---- the search window ----

fn media() -> SourceId {
    SourceId::new("media")
}

fn window() -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::server("media", "srv", "Media"),
            Source::server("docs", "srv", "Docs"),
        ],
        Platform {
            web: true,
            ..Platform::default()
        },
    )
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

fn answer(w: &mut SearchWindow, generation: u64, source: SourceId, paths: &[&str]) {
    let hits =
        index_of(paths.iter().map(|p| file(p, 1, 1))).search(&Query::parse("regex:/").unwrap());
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation,
        source: source.clone(),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished { generation, source });
}

fn generation_of(cmds: &[Cmd]) -> u64 {
    cmds.iter()
        .find_map(|c| match c {
            Cmd::StartServerSearch { generation, .. } => Some(*generation),
            _ => None,
        })
        .expect("a Server search")
}

fn followed(path: &str) -> (SearchWindow, Vec<Cmd>) {
    let mut w = window();
    let link = HitLink::new("media", path);
    w.send(Ev::HitLinkFollowed { link });
    let cmds = started(&mut w);
    (w, cmds)
}

#[test]
fn following_a_link_checks_only_that_database_and_shows_the_query() {
    let path = "/srv/a b/#1.txt";
    let (w, cmds) = followed(path);
    let view = w.view();
    assert_eq!(view.query, HitLink::new("media", path).exact_query());
    let checked: Vec<_> = view
        .sidebar
        .rows
        .iter()
        .filter(|r| r.checked)
        .map(|r| r.source.clone())
        .collect();
    assert_eq!(checked, [media()]);
    let searched: Vec<_> = cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::StartServerSearch { source, query, .. } => Some((source.clone(), query.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        searched,
        [(media(), HitLink::new("media", path).exact_query())]
    );
}

#[test]
fn when_the_hit_arrives_it_is_selected_and_its_preview_is_open() {
    let path = "/srv/a.txt";
    let (mut w, cmds) = followed(path);
    assert!(!w.view().preview_open, "nothing to preview yet");
    answer(&mut w, generation_of(&cmds), media(), &[path]);
    let view = w.view();
    assert_eq!(view.rows.len(), 1);
    assert!(view.rows[0].selected);
    assert!(view.preview_open);
    assert_eq!(
        view.preview_target
            .map(|r| r.hit.published_path().to_string()),
        Some(path.to_string())
    );
    assert!(!view.hit_link_gone);
}

#[test]
fn a_search_that_finds_no_such_hit_says_so_once_it_has_settled() {
    let (mut w, cmds) = followed("/srv/a.txt");
    assert!(!w.view().hit_link_gone, "still searching");
    answer(&mut w, generation_of(&cmds), media(), &[]);
    let view = w.view();
    assert!(view.hit_link_gone);
    assert!(view.rows.is_empty());
}

#[test]
fn dismissing_the_message_leaves_a_normal_empty_search_window() {
    let (mut w, cmds) = followed("/srv/a.txt");
    answer(&mut w, generation_of(&cmds), media(), &[]);
    w.send(Ev::HitLinkGoneDismissed);
    let view = w.view();
    assert!(!view.hit_link_gone);
    assert_eq!(view.query, "", "the exact Query goes with the message");
    let checked: Vec<_> = view
        .sidebar
        .rows
        .iter()
        .filter(|r| r.checked)
        .map(|r| r.source.clone())
        .collect();
    assert_eq!(
        checked,
        [media(), SourceId::new("docs")],
        "Back to search: what was checked before the link is checked again"
    );
}

#[test]
fn a_search_that_failed_is_not_a_hit_that_is_gone() {
    for refusal in 0..3 {
        let (mut w, cmds) = followed("/srv/a.txt");
        let generation = generation_of(&cmds);
        let source = media();
        w.send(match refusal {
            0 => Ev::ServerSearchFailed { generation, source },
            1 => Ev::ServerSearchRateLimited {
                generation,
                source,
                retry_after_secs: 5,
            },
            _ => Ev::ServerSearchUnauthorized { generation, source },
        });
        assert!(!w.view().hit_link_gone, "refusal {refusal}");
    }
}

#[test]
fn a_search_that_failed_and_is_retried_still_finds_the_hit() {
    let path = "/srv/a.txt";
    let (mut w, cmds) = followed(path);
    w.send(Ev::ServerSearchFailed {
        generation: generation_of(&cmds),
        source: media(),
    });
    // the Server is reachable again: the Source is searched again
    w.send(Ev::SourceHealthChanged {
        source: media(),
        health: locate64_core::search_window::SourceHealth::Reachable,
    });
    let generation = generation_of(&w.drain_commands());
    answer(&mut w, generation, media(), &[path]);
    let view = w.view();
    assert!(!view.hit_link_gone);
    assert!(view.rows[0].selected);
}

#[test]
fn a_guest_whose_search_settles_without_the_hit_is_sent_to_sign_in() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            web: true,
            viewer: locate64_core::Viewer::Guest,
            ..Platform::default()
        },
    );
    w.send(Ev::HitLinkFollowed {
        link: HitLink::new("media", "/srv/a.txt"),
    });
    let cmds = started(&mut w);
    answer(&mut w, generation_of(&cmds), media(), &[]);
    assert!(!w.view().hit_link_gone);
    // its own command: the Guest's ordinary "Sign in" is another
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(c, Cmd::SignInForHitLink {})));
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::OpenSettings { .. })));
}

#[test]
fn the_preview_a_link_opens_is_not_stored() {
    let path = "/srv/a.txt";
    let (mut w, cmds) = followed(path);
    w.drain_commands();
    answer(&mut w, generation_of(&cmds), media(), &[path]);
    assert!(w.view().preview_open);
    assert!(w.drain_commands().iter().all(|c| !matches!(
        c,
        Cmd::PersistViewSettings { settings, .. } if settings.preview_open
    )));
    w.send(Ev::PreviewToggled);
    assert!(!w.view().preview_open, "one toggle closes it");
}

#[test]
fn the_route_saying_gone_shows_the_message_over_the_normal_window() {
    let mut w = window();
    w.send(Ev::HitLinkGone);
    let view = w.view();
    assert!(view.hit_link_gone);
    assert!(w.drain_commands().iter().all(|c| !matches!(
        c,
        Cmd::StartServerSearch { .. } | Cmd::ScheduleDebounce { .. }
    )));
    w.send(Ev::HitLinkGoneDismissed);
    assert!(!w.view().hit_link_gone);
}

#[test]
fn typing_takes_the_message_down_and_stops_waiting_for_the_hit() {
    let path = "/srv/a.txt";
    let (mut w, cmds) = followed(path);
    let generation = generation_of(&cmds);
    w.send(Ev::QueryChanged("other".into()));
    w.drain_commands();
    answer(&mut w, generation, media(), &[path]);
    assert!(!w.view().hit_link_gone);
    assert!(!w.view().rows.iter().any(|r| r.selected));
}

#[test]
fn a_preview_the_stored_setting_already_opens_closes_with_one_toggle() {
    let path = "/srv/a.txt";
    let (mut w, cmds) = followed(path);
    let generation = generation_of(&cmds);
    w.send(Ev::ViewSettingsLoaded {
        database: media(),
        settings: Some(locate64_core::search_window::ViewSettings {
            preview_open: true,
            ..Default::default()
        }),
    });
    answer(&mut w, generation, media(), &[path]);
    assert!(w.view().preview_open);
    w.send(Ev::PreviewToggled);
    assert!(!w.view().preview_open);
}

// ---- building the link ----

/// Vectors the web UI's `hitLink` is held to as well (web/tests/hit-link.test.ts).
const VECTORS: &str = include_str!("hit_link_vectors.json");

#[test]
fn the_link_to_a_hit_is_the_origin_with_open_and_the_encoded_names() {
    let vectors: Vec<serde_json::Value> = serde_json::from_str(VECTORS).unwrap();
    assert!(!vectors.is_empty());
    for v in vectors {
        let text = |k: &str| v[k].as_str().unwrap().to_string();
        let link = HitLink::new(text("database"), text("path"));
        assert_eq!(link.to_url(&text("origin")), text("url"));
        let query = text("url").split_once('?').unwrap().1.to_string();
        assert_eq!(HitLink::parse(&query), Some(link));
    }
}

#[test]
fn a_followed_links_hit_that_arrives_in_a_stream_batch_is_counted_as_selected() {
    // a batch does not change what is selected, but this one settles the link
    let path = "/srv/a.txt";
    let (mut w, cmds) = followed(path);
    let generation = generation_of(&cmds);
    w.send(Ev::StreamStarted {
        generation,
        source: media(),
    });
    assert_eq!(w.view().selection.count, 0);
    let hits = index_of([file(path, 1, 1)]).search(&Query::parse("regex:/").unwrap());
    w.send(Ev::StreamBatchReceived {
        generation,
        source: media(),
        hits,
    });
    assert_eq!(w.view().selection.count, 1);
    assert_eq!(w.view_window().selection.count, 1);
}
