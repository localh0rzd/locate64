//! The JSON shape of view settings and Saved searches, 
use locate64_core::search_window::{
    Column, SavedSearch, SavedSearchStore, ViewMode, ViewSettings, saved_search_from_json, saved_search_to_json, view_settings_from_json,
    view_settings_to_json,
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
