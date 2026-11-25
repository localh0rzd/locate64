#![allow(clippy::single_range_in_vec_init)]
//! Rows of the search window: highlight ranges, the Folded-name marker and
//! remapped paths of remote Hits (search-window/10).
use crate::common;
use common::*;
use locate64_core::search_window::{
    Platform, Row, SearchWindow, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{
    Entry, Hit, Index, IndexBuilder, Query, RemapRule, TransformPreset, WireHit, remap_path,
};

fn rule(from: &str, to: &str) -> RemapRule {
    RemapRule::new(from, to)
}

fn accent_index(entries: impl IntoIterator<Item = Entry>) -> Index {
    let mut builder =
        IndexBuilder::new().transform_id(TransformPreset::AccentFolding.id().unwrap());
    for e in entries {
        builder.add(e);
    }
    Index::load(builder.build().expect("builds")).expect("index loads")
}

/// Searches `index` as the Source `id` of a window whose Sources are
/// `sources`, with Remap rules per Server; returns the Source's rows.
fn rows_of(
    sources: Vec<Source>,
    rules: &[(&str, Vec<RemapRule>)],
    id: &str,
    index: &Index,
    query: &str,
) -> Vec<Row> {
    let mut w = SearchWindow::new(sources, Platform::default());
    for (server, rules) in rules {
        w.send(Ev::RemapRulesChanged {
            server: (*server).into(),
            rules: rules.clone(),
        });
    }
    w.send(Ev::QueryChanged(query.into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let hits = index.search(&Query::parse(query).unwrap());
    let sid = SourceId::new(id);
    if id == "home" {
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: sid.clone(),
            hits,
            capped: false,
        });
    } else {
        let total = hits.len() as u64;
        w.send(Ev::ServerPageReceived {
            generation: 1,
            source: sid.clone(),
            offset: 0,
            hits,
            total,
            capped: false,
        });
    }
    w.view()
        .rows
        .into_iter()
        .filter(|r| r.source == sid)
        .collect()
}

fn remote(index: &Index, query: &str, rules: Vec<RemapRule>) -> Vec<Row> {
    rows_of(
        vec![Source::server("m@a", "a.test", "media")],
        &[("a.test", rules)],
        "m@a",
        index,
        query,
    )
}

#[test]
fn rows_carry_highlight_ranges_for_name_and_path() {
    let index = index_of([dir("/data", 1), file("/data/Report.txt", 1, 1)]);
    let rows = remote(&index, "report", vec![]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].hit.name_match_ranges(), [0..6]);
    assert_eq!(rows[0].path_ranges, [6..12]);
    assert_eq!(rows[0].path, "/data/Report.txt");
}

#[test]
fn folded_only_match_is_marked_on_the_hit() {
    let index = accent_index([dir("/d", 1), file("/d/caf\u{e9}.txt", 1, 1)]);
    let rows = remote(&index, "cafe", vec![]);
    assert_eq!(rows[0].hit.folded_name(), Some("cafe.txt"));
}

fn tank() -> Index {
    index_of([
        dir("/mnt", 1),
        dir("/mnt/tank", 1),
        dir("/mnt/tank/media", 1),
        file("/mnt/tank/media/Report.txt", 1, 1),
        file("/mnt/tank/media/a.txt", 1, 1),
    ])
}

#[test]
fn matching_rule_remaps_the_path() {
    let rows = remote(&tank(), "report", vec![rule("/mnt/tank", "/home/me/tank")]);
    assert_eq!(rows[0].path, "/home/me/tank/media/Report.txt");
    assert_eq!(rows[0].hit.published_path(), "/mnt/tank/media/Report.txt");
    assert_eq!(rows[0].path_ranges, [20..26]);
    assert_eq!(&rows[0].path[20..26], "Report");
}

#[test]
fn first_matching_rule_wins() {
    let rules = vec![rule("/mnt/tank/media", "/x"), rule("/mnt/tank", "/y")];
    assert_eq!(remote(&tank(), "a.txt", rules)[0].path, "/x/a.txt");
    let rules = vec![rule("/mnt/tank", "/y"), rule("/mnt/tank/media", "/x")];
    assert_eq!(remote(&tank(), "a.txt", rules)[0].path, "/y/media/a.txt");
}

#[test]
fn rules_match_whole_path_segments_only() {
    let index = index_of([
        dir("/mnt", 1),
        dir("/mnt/tankful", 1),
        file("/mnt/tankful/a.txt", 1, 1),
    ]);
    let rows = remote(&index, "a.txt", vec![rule("/mnt/tank", "/y")]);
    assert_eq!(rows[0].path, "/mnt/tankful/a.txt");
}

#[test]
fn unmatched_published_path_is_shown_unchanged() {
    let index = index_of([dir("/data", 1), file("/data/a.txt", 1, 1)]);
    let rows = remote(&index, "a.txt", vec![rule("/mnt", "/y")]);
    assert_eq!(rows[0].path, "/data/a.txt");
    assert_eq!(rows[0].path_ranges, [6..11]);
}

#[test]
fn a_match_inside_the_replaced_prefix_is_not_highlighted_in_the_remapped_path() {
    let index = index_of([dir("/tank", 1), file("/tank/a.txt", 1, 1)]);
    let rows = remote(&index, "path:tank a.txt", vec![rule("/tank", "/home/me")]);
    assert_eq!(rows[0].path, "/home/me/a.txt");
    assert_eq!(rows[0].path_ranges, [9..14]);
}

#[test]
fn a_root_target_does_not_double_or_drop_the_slash() {
    let rows = remote(&tank(), "a.txt", vec![rule("/mnt/tank", "/")]);
    assert_eq!(rows[0].path, "/media/a.txt");
    assert_eq!(rows[0].path_ranges, [7..12]);
    assert_eq!(remap_path(&[rule("/mnt", "/")], "/mnt").0, "/");
}

#[test]
fn local_sources_are_never_remapped() {
    let index = index_of([dir("/mnt", 1), file("/mnt/a.txt", 1, 1)]);
    let rows = rows_of(
        vec![
            Source::local("home"),
            Source::server("m@a", "a.test", "media"),
        ],
        &[("a.test", vec![rule("/mnt", "/m")])],
        "home",
        &index,
        "a.txt",
    );
    assert_eq!(rows[0].path, "/mnt/a.txt");
}

#[test]
fn each_server_has_its_own_rules() {
    let index = index_of([dir("/mnt", 1), file("/mnt/a.txt", 1, 1)]);
    let sources = || {
        vec![
            Source::server("m@a", "a.test", "media"),
            Source::server("m@b", "b.test", "media"),
        ]
    };
    let rules = [
        ("a.test", vec![rule("/mnt", "/from-a")]),
        ("b.test", vec![rule("/mnt", "/from-b")]),
    ];
    assert_eq!(
        rows_of(sources(), &rules, "m@a", &index, "a.txt")[0].path,
        "/from-a/a.txt"
    );
    assert_eq!(
        rows_of(sources(), &rules, "m@b", &index, "a.txt")[0].path,
        "/from-b/a.txt"
    );
}

#[test]
fn rules_apply_to_rows_already_shown_when_they_change() {
    let index = index_of([dir("/mnt", 1), file("/mnt/a.txt", 1, 1)]);
    let mut w = SearchWindow::new(
        vec![Source::server("m@a", "a.test", "media")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("a.txt".into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 0,
        hits: index.search(&Query::parse("a.txt").unwrap()),
        total: 1,
        capped: false,
    });
    assert_eq!(w.view().rows[0].path, "/mnt/a.txt");
    w.send(Ev::RemapRulesChanged {
        server: "a.test".into(),
        rules: vec![rule("/mnt", "/m")],
    });
    assert_eq!(w.view().rows[0].path, "/m/a.txt");
}

#[test]
fn windows_targets_use_backslashes() {
    let index = index_of([
        dir("/mnt", 1),
        dir("/mnt/tank", 1),
        dir("/mnt/tank/media", 1),
        file("/mnt/tank/media/Report.txt", 1, 1),
    ]);
    let rows = remote(&index, "report", vec![rule("/mnt/tank", "\\\\nas\\data\\")]);
    assert_eq!(rows[0].path, "\\\\nas\\data\\media\\Report.txt");
    assert_eq!(&rows[0].path[rows[0].path_ranges[0].clone()], "Report");
    assert_eq!(&rows[0].path[rows[0].path_ranges[0].end..], ".txt");

    let rows = remote(&index, "report", vec![rule("/mnt/tank", "X:\\")]);
    assert_eq!(rows[0].path, "X:\\media\\Report.txt");
    assert_eq!(&rows[0].path[rows[0].path_ranges[0].clone()], "Report");
    let rows = remote(&index, "report", vec![rule("/mnt/tank", "d:")]);
    assert_eq!(rows[0].path, "d:\\media\\Report.txt");
    assert_eq!(
        remap_path(&[rule("/mnt/tank", "X:\\")], "/mnt/tank").0,
        "X:\\"
    );
}

#[test]
fn remap_path_reports_the_replaced_prefix_lengths() {
    let (path, prefix) = remap_path(&[rule("/mnt", "/home/me")], "/mnt/a");
    assert_eq!(path, "/home/me/a");
    let p = prefix.unwrap();
    assert_eq!((p.published_len, p.target_len), (4, 8));
    assert_eq!(
        remap_path(&[rule("/x", "/y")], "/mnt/a"),
        ("/mnt/a".into(), None)
    );
}

#[test]
fn bad_ranges_from_a_server_are_dropped() {
    let json = r#"{"database":null,"path":"/d/caf\u00e9.txt","type":"file",
        "flags":{"hidden":false,"system":false,"readonly":false,"symlink":false},
        "size":1,"folder_size":null,"entry_count":null,"mtime":0,"btime":null,
        "name_match_ranges":[[0,3],[3,4],[2,99],[4,2]],
        "path_match_ranges":[[3,6],[6,7],[0,500]],
        "rank_class":"substring"}"#;
    let hit: Hit = serde_json::from_str::<WireHit>(json).unwrap().into();
    // Name `caf\u{e9}.txt`: 3..4 splits the two-byte `\u{e9}`; 2..99 and 4..2 are invalid.
    assert_eq!(hit.name_match_ranges(), [0..3]);
    // Path `/d/caf\u{e9}.txt`: 6..7 splits the `\u{e9}`; 0..500 is out of bounds.
    assert_eq!(hit.path_match_ranges(), [3..6]);
}
