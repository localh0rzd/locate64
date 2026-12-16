//! What the open search window takes from the config file without a restart:
//! Remap rules, the language and the thumbnail settings.

use locate64_core::WireHit;
use locate64_core::search_window::Language;
use locate64_core::search_window::{
    Platform, RemapRule, SearchWindow, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_gui::live_config::LiveConfig;
use locate64_gui::render::row_view;

const SERVER: &str = "https://nas.example/";

fn config(rules: &[(&str, &str)]) -> String {
    let mut text = format!("[servers.\"{SERVER}\"]\nusername = \"u\"\n");
    for (from, to) in rules {
        text.push_str(&format!(
            "[[servers.\"{SERVER}\".remap]]\nfrom = \"{from}\"\nto = \"{to}\"\n"
        ));
    }
    text
}

fn remap_of(events: &[Ev]) -> Vec<(String, Vec<RemapRule>)> {
    events
        .iter()
        .filter_map(|e| match e {
            Ev::RemapRulesChanged { server, rules } => Some((server.clone(), rules.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn remap_rules_of_the_config_are_sent_at_startup() {
    let (_live, events) = LiveConfig::start(&config(&[("/srv/media", "/mnt/m")]), None);
    assert_eq!(
        remap_of(&events),
        vec![(
            "https://nas.example".to_string(),
            vec![RemapRule::new("/srv/media", "/mnt/m")]
        )]
    );
}

#[test]
fn a_changed_remap_rule_is_sent_and_an_unchanged_one_is_not() {
    let (mut live, _) = LiveConfig::start(&config(&[("/srv/media", "/mnt/m")]), None);
    let same = live.changed(&config(&[("/srv/media", "/mnt/m")]), None);
    assert!(same.events.is_empty());

    let edited = live.changed(&config(&[("/srv/media", "/mnt/other")]), None);
    assert_eq!(
        remap_of(&edited.events),
        vec![(
            "https://nas.example".to_string(),
            vec![RemapRule::new("/srv/media", "/mnt/other")]
        )]
    );
}

#[test]
fn a_removed_server_loses_its_rules() {
    let (mut live, _) = LiveConfig::start(&config(&[("/srv/media", "/mnt/m")]), None);
    let gone = live.changed("", None);
    assert_eq!(
        remap_of(&gone.events),
        vec![("https://nas.example".to_string(), vec![])]
    );
}

#[test]
fn text_that_does_not_parse_changes_nothing() {
    let (mut live, _) = LiveConfig::start(&config(&[("/srv/media", "/mnt/m")]), None);
    let half = live.changed("[servers.nas\n", None);
    assert!(half.events.is_empty());
    assert_eq!(half.thumbnails, None);
}

/// The path column of the one Server Hit of `/srv/media/report.txt`, after
/// the events of the config went into the window.
fn shown_path(
    events: Vec<Ev>,
    later: Option<Vec<Ev>>,
) -> (SearchWindow, impl Fn(&SearchWindow) -> String) {
    let mut w = SearchWindow::new(
        vec![Source::server("m@nas", SERVER, "media")],
        Platform::default(),
    );
    for e in events.into_iter().chain(later.into_iter().flatten()) {
        w.send(e);
    }
    w.send(Ev::QueryChanged("report".into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let hit: WireHit = serde_json::from_value(serde_json::json!({
        "database": "media", "path": "/srv/media/report.txt", "type": "file",
        "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
        "size": 1, "folder_size": null, "entry_count": null, "mtime": 0, "btime": null,
        "name_match_ranges": [], "path_match_ranges": [],
        "folded_name": null, "rank_class": "substring"
    }))
    .unwrap();
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@nas"),
        offset: 0,
        hits: vec![hit.into()],
        total: 1,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: SourceId::new("m@nas"),
    });
    let path = |w: &SearchWindow| {
        let v = w.view();
        let row = row_view(&v.rows[0], &v.columns);
        row.path_segments.iter().map(|s| s.text.as_str()).collect()
    };
    (w, path)
}

#[test]
fn a_remap_rule_shows_on_server_hits_from_startup_and_after_a_change() {
    let (mut live, startup) = LiveConfig::start(&config(&[("/srv/media", "/mnt/m")]), None);
    let (mut w, path) = shown_path(startup, None);
    assert_eq!(path(&w), "/mnt/m/report.txt");

    for e in live
        .changed(&config(&[("/srv/media", "/mnt/other")]), None)
        .events
    {
        w.send(e);
    }
    assert_eq!(path(&w), "/mnt/other/report.txt");
}

#[test]
fn a_language_change_reaches_the_window() {
    let mut w = SearchWindow::new(vec![], Platform::default());
    assert_eq!(w.language(), Language::default());
    let (mut live, _) = LiveConfig::start("", None);
    let changed = live.changed("[appearance]\nlanguage = \"de\"\n", None);
    for e in changed.events {
        w.send(e);
    }
    assert_eq!(w.language(), Language::from_code("de").unwrap());
    // without the key the OS language applies again
    let back = live.changed("", Some("de_DE.UTF-8"));
    assert!(back.events.is_empty(), "still German");
    let en = live.changed("", Some("en_US.UTF-8"));
    for e in en.events {
        w.send(e);
    }
    assert_eq!(w.language(), Language::from_code("en").unwrap());
}

#[test]
fn thumbnail_settings_are_reported_only_when_they_change() {
    let (mut live, _) = LiveConfig::start("", None);
    assert_eq!(live.changed("", None).thumbnails, None);
    let text = "[thumbnails]\nnetwork_limit_mb = 7\n";
    let got = live.changed(text, None).thumbnails;
    assert_eq!(got.unwrap().network_limit_mb, 7);
    assert_eq!(live.changed(text, None).thumbnails, None);
}

/// An absolute `scan_path` on this platform: a Root's must be, and `/x` is not on Windows.
const SCAN_PATH: &str = if cfg!(windows) { r"C:\x" } else { "/x" };

fn databases(names: &[&str]) -> String {
    names
        .iter()
        .map(|n| format!("[databases.{n}]\n[[databases.{n}.roots]]\nscan_path = '{SCAN_PATH}'\n"))
        .collect()
}

#[test]
fn local_databases_added_removed_or_renamed_are_sent_as_the_whole_list() {
    let (mut live, _) = LiveConfig::start(&databases(&["home"]), None);
    let same = live.changed(&databases(&["home"]), None);
    assert!(same.local_databases.is_none());
    assert!(same.events.is_empty());
    let added = live.changed(&databases(&["home", "extra"]), None);
    assert_eq!(
        added.local_databases,
        Some(vec!["extra".to_string(), "home".to_string()])
    );
    assert!(matches!(
        added.events.as_slice(),
        [Ev::LocalDatabasesChanged { databases }] if databases == &["extra", "home"]
    ));
    let renamed = live.changed(&databases(&["home", "other"]), None);
    assert_eq!(renamed.local_databases.unwrap(), ["home", "other"]);
    let removed = live.changed(&databases(&[]), None);
    assert_eq!(removed.local_databases, Some(Vec::new()));
}

#[test]
fn a_half_edited_config_keeps_the_local_databases() {
    let (mut live, _) = LiveConfig::start(&databases(&["home"]), None);
    let broken = live.changed("[databases.home\n", None);
    assert!(broken.local_databases.is_none());
    assert!(broken.events.is_empty());
}

#[test]
fn a_database_added_to_the_config_shows_in_the_window_and_a_removed_one_goes() {
    let (mut live, _) = LiveConfig::start(&databases(&["home"]), None);
    let mut window = SearchWindow::new(vec![Source::local("home")], Platform::default());
    for event in live.changed(&databases(&["home", "extra"]), None).events {
        window.send(event);
    }
    let ids = |w: &SearchWindow| -> Vec<String> {
        w.view()
            .sidebar
            .rows
            .iter()
            .map(|r| r.source.as_str().to_string())
            .collect()
    };
    assert_eq!(ids(&window), ["extra", "home"]);
    for event in live.changed(&databases(&["home"]), None).events {
        window.send(event);
    }
    assert_eq!(ids(&window), ["home"]);
    assert_eq!(window.view().source_gone.unwrap().id, "status-source-gone");
}

#[test]
fn a_database_added_updated_and_removed_in_the_config_goes_through_searcher_and_window() {
    use locate64_core::search_window::SearchWindowCommand as Cmd;
    use locate64_core::{Config, UpdateOutcome, update};
    use locate64_gui::LocalSearcher;
    use locate64_gui::update_host::{Announcement, NewsKind, UpdateNews};

    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("report.txt"), "x").unwrap();
    let data = tempfile::tempdir().unwrap();
    let text = |names: &[&str]| -> String {
        names
            .iter()
            .map(|n| {
                format!(
                    "[databases.{n}]\n[[databases.{n}.roots]]\nscan_path = '{}'\n",
                    tree.path().display()
                )
            })
            .collect()
    };
    let start = text(&["home"]);
    update(
        Config::parse(&start).unwrap().database("home").unwrap(),
        data.path(),
    )
    .unwrap();
    let searcher = LocalSearcher::open(data.path(), &Config::parse(&start).unwrap());
    let (mut live, _) = LiveConfig::start(&start, None);
    let mut window = SearchWindow::new(searcher.sources(), Platform::default());
    window.send(Ev::QueryChanged("report".into()));
    window.send(Ev::DebounceElapsed { generation: 1 });
    let run = |w: &mut SearchWindow| {
        for cmd in w.drain_commands() {
            if let Cmd::RunLocalSearch {
                generation,
                source,
                parsed,
                order,
                ..
            } = cmd
            {
                for event in searcher.run(generation, &source, &parsed, order) {
                    w.send(event);
                }
            }
        }
    };
    run(&mut window);
    let sources_of_rows = |w: &SearchWindow| -> Vec<String> {
        w.view()
            .rows
            .iter()
            .map(|r| r.source.as_str().to_string())
            .collect()
    };
    assert_eq!(sources_of_rows(&window), ["home"]);
    // added in the config: the Source shows, searched, empty before its first Update
    let changes = live.changed(&text(&["extra", "home"]), None);
    assert!(changes.apply_to_host(&searcher, &[]));
    for event in changes.events {
        window.send(event);
    }
    run(&mut window);
    assert_eq!(window.view().sidebar.rows.len(), 2);
    assert_eq!(sources_of_rows(&window), ["home"]);
    // its first Update ends: the sink reopens the Index and the window refreshes
    update(
        Config::parse(&text(&["extra"]))
            .unwrap()
            .database("extra")
            .unwrap(),
        data.path(),
    )
    .unwrap();
    let news = Announcement::Update(UpdateNews {
        server: None,
        database: "extra".into(),
        kind: NewsKind::Finished {
            outcome: UpdateOutcome::Succeeded,
            problem: None,
            result: None,
            now: std::time::SystemTime::now(),
        },
    });
    searcher.reopen(&SourceId::new(news.replaced_local_index().unwrap()));
    for event in news.search_events() {
        window.send(event);
    }
    run(&mut window);
    assert!(sources_of_rows(&window).contains(&"extra".to_string()));
    // removed: gone with its Hits
    let changes = live.changed(&text(&["home"]), None);
    changes.apply_to_host(&searcher, &[]);
    for event in changes.events {
        window.send(event);
    }
    assert_eq!(sources_of_rows(&window), ["home"]);
    assert_eq!(searcher.source_ids(), [SourceId::new("home")]);
}

#[test]
fn databases_newly_marked_synced_are_reported_by_server() {
    let text = |synced: &str| format!("[servers.\"{SERVER}\"]\nusername = \"u\"\n{synced}");
    let marked = format!("[servers.\"{SERVER}\".synced.docs]\nautomatic = true\n");
    let (mut live, _) = LiveConfig::start(&text(""), None);
    assert!(live.changed(&text(""), None).synced.is_empty());
    let got = live.changed(&text(&marked), None).synced;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].server, locate64_core::normal_url(SERVER));
    assert_eq!(got[0].username, "u");
    assert_eq!(got[0].marked[0].database, "docs");
    assert!(got[0].marked[0].automatic);
    assert!(live.changed(&text(&marked), None).synced.is_empty());
    assert!(live.changed(&text(""), None).synced[0].marked.is_empty());
}

fn signed_in(url: &str, token_id: i64) -> String {
    format!(
        "[servers.\"{url}\"]\nusername = \"u\"\ntoken_id = {token_id}\ntoken_storage = \"file\"\n"
    )
}

#[test]
fn servers_signed_in_removed_or_signed_in_again_are_reported() {
    let (mut live, _) = LiveConfig::start(&signed_in(SERVER, 1), None);
    // nothing to do with the connection: Remap rules, an unrelated edit
    assert!(
        !live
            .changed(&format!("{}[ui]\n", signed_in(SERVER, 1)), None)
            .servers
    );
    let other = "https://other.example/";
    let both = format!("{}{}", signed_in(SERVER, 1), signed_in(other, 2));
    assert!(live.changed(&both, None).servers, "signed in");
    assert!(!live.changed(&both, None).servers);
    assert!(live.changed(&signed_in(SERVER, 1), None).servers, "removed");
    assert!(
        live.changed(&signed_in(SERVER, 5), None).servers,
        "new token"
    );
    let guest = format!("[servers.\"{SERVER}\"]\nguest = true\n");
    assert!(live.changed(&guest, None).servers, "continue as guest");
    assert!(live.changed("", None).servers, "signed out");
}

#[test]
fn a_changed_tls_pin_is_reported_with_every_pin() {
    let pin = "ab".repeat(32);
    let other = "cd".repeat(32);
    let with = |pin: &str| format!("{}tls_fingerprint = \"{pin}\"\n", signed_in(SERVER, 1));
    let (mut live, _) = LiveConfig::start(&with(&pin), None);
    assert!(live.changed(&with(&pin), None).pins.is_none());
    let pins = live.changed(&with(&other), None).pins.unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].0, SERVER);
    assert!(
        live.changed(&signed_in(SERVER, 1), None)
            .pins
            .unwrap()
            .is_empty()
    );
}

fn marked(url: &str) -> String {
    format!(
        "{}[servers.\"{url}\".synced.main]\nautomatic = true\n",
        signed_in(url, 1)
    )
}

#[test]
fn a_sign_in_and_a_first_mark_before_the_probe_returns_are_followed_with_the_marks() {
    use locate64_gui::live_config::{Follow, Probes};
    let (mut live, _) = LiveConfig::start("", None);
    let probes = Probes::default();
    // signed in: the Servers are asked
    let Follow::Servers(config) = live.changed(&signed_in(SERVER, 1), None).follow else {
        panic!("a sign-in is followed by asking the Servers");
    };
    probes.set_latest(config);
    // marked before that probe ran: only the marks differ
    let Follow::Syncs(config) = live.changed(&marked(SERVER), None).follow else {
        panic!("a first mark is followed by the sync coordinators");
    };
    probes.set_latest(config);
    // the probe applies the newest config, with the mark
    let seen = probes.run(|c| c.servers()[0].synced.len());
    assert_eq!(seen, Some(1));
}

#[test]
fn nothing_is_followed_without_a_change_and_a_half_made_edit_is_followed_later() {
    use locate64_gui::live_config::Follow;
    let (mut live, _) = LiveConfig::start("", None);
    assert!(matches!(live.changed("", None).follow, Follow::Nothing));
    // a malformed Remap rule: the Servers read, the whole config does not parse
    let broken = format!(
        "{}[[servers.\"{SERVER}\".remap]]\nfrom = \"\"\nto = \"\"\n",
        signed_in(SERVER, 1)
    );
    assert!(locate64_core::Config::parse(&broken).is_err());
    assert!(matches!(
        live.changed(&broken, None).follow,
        Follow::Nothing
    ));
    // fixed: the sign-in that was seen before is followed now
    assert!(matches!(
        live.changed(&signed_in(SERVER, 1), None).follow,
        Follow::Servers(_)
    ));
    assert!(matches!(
        live.changed(&signed_in(SERVER, 1), None).follow,
        Follow::Nothing
    ));
}
