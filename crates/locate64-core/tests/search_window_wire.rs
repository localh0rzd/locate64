//! The JSON shape of view settings and Saved searches,
use locate64_core::search_window::{
    Column, SavedSearch, SavedSearchStore, ViewMode, ViewSettings, saved_search_from_json,
    saved_search_to_json, view_settings_from_json, view_settings_to_json,
};
use locate64_core::{Direction, Order, SortKey};
use serde_json::json;

fn custom() -> ViewSettings {
    ViewSettings {
        view: ViewMode::Thumbnails,
        optional_columns: vec![Column::Ext, Column::Created],
        sort: Order::By(SortKey::Modified, Direction::Descending),
        preview_open: true,
        preview_width: 500,
        thumbnail_size: 96,
    }
}

#[test]
fn settings_survive_a_round_trip_through_json() {
    assert_eq!(
        view_settings_from_json(&view_settings_to_json(&custom())),
        Some(custom())
    );
    let defaults = ViewSettings::default();
    assert_eq!(
        view_settings_from_json(&view_settings_to_json(&defaults)),
        Some(defaults)
    );
}

#[test]
fn the_json_shape_is_fixed() {
    assert_eq!(
        view_settings_to_json(&custom()),
        json!({
            "view": "thumbnails",
            "optional_columns": ["ext", "created"],
            "sort": {"key": "modified", "direction": "desc"},
            "preview_open": true,
            "preview_width": 500,
            "thumbnail_size": 96
        })
    );
    assert_eq!(
        view_settings_to_json(&ViewSettings::default())["sort"],
        json!("ranked")
    );
}

#[test]
fn missing_or_unknown_fields_fall_back_to_defaults() {
    let got = view_settings_from_json(&json!({"view": "list", "sort": "bogus", "extra": 1}));
    assert_eq!(
        got,
        Some(ViewSettings {
            view: ViewMode::List,
            ..ViewSettings::default()
        })
    );
    assert_eq!(view_settings_from_json(&json!("nope")), None);
    assert_eq!(view_settings_from_json(&json!(null)), None);
}

#[test]
fn out_of_range_sizes_are_clamped() {
    let got = view_settings_from_json(&json!({"preview_width": 5, "thumbnail_size": 99999}));
    let got = got.unwrap();
    assert_eq!(
        got.preview_width,
        locate64_core::search_window::MIN_PREVIEW_WIDTH
    );
    assert_eq!(
        got.thumbnail_size,
        locate64_core::search_window::MAX_THUMBNAIL_SIZE
    );
}

fn account() -> SavedSearchStore {
    SavedSearchStore::Account {
        server: "http://srv.test".into(),
    }
}

#[test]
fn a_saved_search_body_is_name_query_and_view_settings() {
    let s = SavedSearch {
        name: "docs".into(),
        store: account(),
        query: "ext:pdf".into(),
        settings: ViewSettings::default(),
        id: Some(3),
    };
    let body = saved_search_to_json(&s);
    assert_eq!(body["name"], "docs");
    assert_eq!(body["query"], "ext:pdf");
    assert_eq!(body["view_settings"]["view"], "details");
    assert_eq!(body.as_object().unwrap().len(), 3);
}

#[test]
fn a_saved_search_is_read_back_with_the_store_and_id_given() {
    let got = saved_search_from_json(
        account(),
        &json!({"name": "docs", "query": "ext:pdf", "view_settings": {"view": "list"}}),
        Some(4),
    )
    .unwrap();
    assert_eq!(
        (got.id, got.name.as_str(), got.query.as_str()),
        (Some(4), "docs", "ext:pdf")
    );
    assert_eq!(got.settings.view, ViewMode::List);
    assert_eq!(got.store, account());
    assert!(saved_search_from_json(account(), &json!({"query": "x"}), None).is_none());
    assert!(saved_search_from_json(account(), &json!(3), None).is_none());
    let bare =
        saved_search_from_json(SavedSearchStore::Local, &json!({"name": "n"}), None).unwrap();
    assert_eq!(bare.settings, ViewSettings::default());
}

#[test]
fn every_sort_key_and_direction_round_trips() {
    for key in [
        SortKey::Name,
        SortKey::Path,
        SortKey::Size,
        SortKey::Modified,
        SortKey::Created,
    ] {
        for direction in [Direction::Ascending, Direction::Descending] {
            let settings = ViewSettings {
                sort: Order::By(key, direction),
                ..ViewSettings::default()
            };
            assert_eq!(
                view_settings_from_json(&view_settings_to_json(&settings)),
                Some(settings)
            );
        }
    }
}

#[test]
fn the_models_serde_json_is_the_wire_shape() {
    for settings in [custom(), ViewSettings::default()] {
        let wire = view_settings_to_json(&settings);
        assert_eq!(serde_json::to_value(&settings).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ViewSettings>(wire).unwrap(),
            settings
        );
    }
    assert_eq!(
        serde_json::to_value(Order::By(SortKey::Size, Direction::Ascending)).unwrap(),
        json!({"key": "size", "direction": "asc"})
    );
    assert_eq!(
        serde_json::to_value(Order::Ranked).unwrap(),
        json!("ranked")
    );
    assert_eq!(
        serde_json::to_value(ViewMode::Thumbnails).unwrap(),
        json!("thumbnails")
    );
    assert_eq!(
        serde_json::to_value(Column::Created).unwrap(),
        json!("created")
    );
    assert_eq!(
        serde_json::from_value::<Column>(json!("ext")).unwrap(),
        Column::Ext
    );
}

#[test]
fn a_saved_search_is_its_wire_body_plus_store_and_id() {
    let search = SavedSearch {
        name: "big".into(),
        store: SavedSearchStore::Local,
        query: "size:>1M".into(),
        settings: custom(),
        id: Some(7),
    };
    let wire = saved_search_to_json(&search);
    let model = serde_json::to_value(&search).unwrap();
    for field in ["name", "query", "view_settings"] {
        assert_eq!(model[field], wire[field], "{field}");
    }
    assert_eq!(model["id"], json!(7));
    assert_eq!(model["store"], json!("Local"));
    assert_eq!(
        serde_json::from_value::<SavedSearch>(model).unwrap(),
        search
    );
}

#[test]
fn event_times_are_unix_seconds() {
    use locate64_core::search_window::{ProgressReport, UpdatePhase, UpdateProgress};
    use std::time::{Duration, UNIX_EPOCH};
    let report = ProgressReport {
        progress: UpdateProgress {
            phase: UpdatePhase::Scanning,
            files: 1,
            folders: 2,
            bytes: 3,
            errors: 0,
            recent_dir: "/x".into(),
            started: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        },
        previous_entries: None,
        now: UNIX_EPOCH + Duration::from_secs(1_700_000_010),
    };
    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(value["now"], json!(1_700_000_010u64));
    assert_eq!(value["progress"]["started"], json!(1_700_000_000u64));
    let back: ProgressReport = serde_json::from_value(value).unwrap();
    assert_eq!(back, report);
}

#[test]
fn a_saved_search_in_serde_json_is_read_like_the_wire_body() {
    // One decoding path: null or missing view settings are the defaults.
    let read = |v| serde_json::from_value::<SavedSearch>(v);
    let expected = SavedSearch {
        name: "n".into(),
        store: SavedSearchStore::Local,
        query: "q".into(),
        settings: ViewSettings::default(),
        id: None,
    };
    assert_eq!(
        read(json!({"name": "n", "query": "q", "view_settings": null})).unwrap(),
        expected
    );
    assert_eq!(read(json!({"name": "n", "query": "q"})).unwrap(), expected);
    assert_eq!(
        read(json!({"name": "n", "store": {"Account": {"server": "srv"}}, "id": 3}))
            .unwrap()
            .id,
        Some(3)
    );
    assert!(read(json!({"query": "q"})).is_err(), "a name is required");
}
