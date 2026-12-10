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
