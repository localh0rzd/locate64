//! The Window state fragment (window-state/01): readable `key=value` pairs, defaults left out,
//! lenient reading.
use locate64_core::search_window::{Column, SourceId, ViewMode, ViewSettings};
use locate64_core::settings_window::SettingsCategory;
use locate64_core::{Direction, HitLink, Order, SortKey, WindowState};

fn with_view_settings(view_settings: ViewSettings) -> WindowState {
    WindowState {
        view_settings,
        ..Default::default()
    }
}

const AWKWARD: &str = "a&b=c#d:e,f%g h/ü日本 +?\"'";

fn every_key() -> WindowState {
    WindowState {
        query: AWKWARD.to_string(),
        sources: Some(vec![SourceId::new("docs"), SourceId::new(AWKWARD)]),
        hit: Some(HitLink::new(AWKWARD, format!("/home/{AWKWARD}/x:y.txt"))),
        view_settings: ViewSettings {
            view: ViewMode::Thumbnails,
            optional_columns: vec![Column::Type, Column::Created, Column::Ext, Column::Flags],
            sort: Order::By(SortKey::Modified, Direction::Descending),
            preview_open: true,
            preview_width: 512,
            thumbnail_size: 200,
        },
        viewer: true,
        category: Some(SettingsCategory::WhatYouCanSearch),
    }
}

#[test]
fn every_key_round_trips_with_awkward_characters() {
    let state = every_key();
    let fragment = state.to_fragment();
    assert!(
        !fragment.contains('#') && !fragment.contains(' '),
        "{fragment}"
    );
    assert_eq!(WindowState::from_fragment(&fragment), state);
}

#[test]
fn the_fragment_is_readable_key_value_pairs() {
    let state = WindowState {
        query: "cat photos".into(),
        sources: Some(vec![SourceId::new("a"), SourceId::new("b")]),
        hit: Some(HitLink::new("docs", "/x/y.txt")),
        view_settings: ViewSettings {
            view: ViewMode::List,
            optional_columns: vec![Column::Ext, Column::Created],
            sort: Order::By(SortKey::Size, Direction::Ascending),
            preview_open: true,
            preview_width: 400,
            thumbnail_size: 96,
        },
        viewer: true,
        category: Some(SettingsCategory::IndexedFolders),
    };
    assert_eq!(
        state.to_fragment(),
        "q=cat%20photos&src=a,b&hit=docs:/x/y.txt&view=list&cols=ext,created&sort=size-asc\
         &preview=1&pw=400&ts=96&viewer=1&cat=indexed-folders"
    );
}

#[test]
fn every_view_sort_and_category_round_trips() {
    for view in [ViewMode::Details, ViewMode::List, ViewMode::Thumbnails] {
        let s = with_view_settings(ViewSettings {
            view,
            ..Default::default()
        });
        assert_eq!(WindowState::from_fragment(&s.to_fragment()), s);
    }
    let keys = [
        SortKey::Name,
        SortKey::Path,
        SortKey::Size,
        SortKey::Modified,
        SortKey::Created,
    ];
    for key in keys {
        for dir in [Direction::Ascending, Direction::Descending] {
            let s = with_view_settings(ViewSettings {
                sort: Order::By(key, dir),
                ..Default::default()
            });
            assert_eq!(WindowState::from_fragment(&s.to_fragment()), s);
        }
    }
    let s = with_view_settings(ViewSettings::default());
    assert_eq!(s.to_fragment(), "");
    use SettingsCategory::*;
    for c in [
        General,
        IndexedFolders,
        WebLinks,
        Account,
        Server,
        WhatYouCanSearch,
        SignIn,
    ] {
        let s = WindowState {
            category: Some(c),
            ..Default::default()
        };
        assert_eq!(WindowState::from_fragment(&s.to_fragment()), s);
    }
}

#[test]
fn defaults_are_left_out() {
    assert_eq!(WindowState::default().to_fragment(), "");
    assert_eq!(WindowState::from_fragment(""), WindowState::default());
    let s = WindowState {
        query: "x".into(),
        ..Default::default()
    };
    assert_eq!(s.to_fragment(), "q=x");
}

#[test]
fn an_unknown_key_is_ignored_and_the_rest_applies() {
    let s = WindowState::from_fragment("zzz=1&q=hello&v=2&view=list&bare");
    assert_eq!(
        s,
        WindowState {
            query: "hello".into(),
            view_settings: ViewSettings {
                view: ViewMode::List,
                ..Default::default()
            },
            ..Default::default()
        }
    );
}

#[test]
fn a_leading_hash_is_tolerated() {
    assert_eq!(WindowState::from_fragment("#q=a").query, "a");
}

#[test]
fn an_unparseable_value_is_ignored_for_each_key() {
    let bad = [
        "q=%ZZ",
        "q=%FF",
        "src=",
        "src=%ZZ",
        "hit=nocolon",
        "hit=:/p",
        "hit=db:",
        "hit=%ZZ:/p",
        "view=grid",
        "cols=ext,bogus",
        "cols=name",
        "sort=size",
        "sort=bogus-asc",
        "sort=size-up",
        "preview=2",
        "pw=wide",
        "pw=-3",
        "ts=big",
        "ts=-3",
        "viewer=yes",
        "cat=nowhere",
    ];
    for b in bad {
        let s = WindowState::from_fragment(&format!("view=thumbs&{b}&cat=server"));
        let expected = WindowState {
            view_settings: ViewSettings {
                view: ViewMode::Thumbnails,
                ..Default::default()
            },
            category: Some(SettingsCategory::Server),
            ..Default::default()
        };
        assert_eq!(s, expected, "{b}");
    }
}

#[test]
fn a_size_out_of_range_is_clamped() {
    let s = WindowState::from_fragment("pw=5000&ts=1");
    assert_eq!(s.view_settings.preview_width, 900);
    assert_eq!(s.view_settings.thumbnail_size, 48);
}

#[test]
fn a_repeated_key_takes_the_last_value_that_parses() {
    let s = WindowState::from_fragment("q=a&view=list&q=b&view=grid&q=%ZZ");
    assert_eq!(s.query, "b");
    assert_eq!(s.view_settings.view, ViewMode::List);
}

#[test]
fn duplicate_columns_are_dropped_on_reading() {
    let s = WindowState::from_fragment("cols=ext,ext,created");
    assert_eq!(
        s.view_settings.optional_columns,
        vec![Column::Ext, Column::Created]
    );
}

#[test]
fn what_cannot_be_read_back_is_not_written() {
    let s = WindowState {
        sources: Some(vec![]),
        hit: Some(HitLink::new("", "/p")),
        ..Default::default()
    };
    assert_eq!(s.to_fragment(), "");
    let s = WindowState {
        hit: Some(HitLink::new("db", "")),
        ..Default::default()
    };
    assert_eq!(s.to_fragment(), "");
}
