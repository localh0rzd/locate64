//! The JSON boundary of the search-window model, tested natively: the same
//! functions the `#[wasm_bindgen]` wrappers call.
use locate64_wasm::Model;
use serde_json::{Value, json};

const SOURCES: &str = r#"[
    {"id": "media", "server": "srv", "display_name": "Media"},
    {"id": "docs", "server": "srv", "display_name": "Docs"}
]"#;

fn web_model() -> Model {
    Model::new(
        SOURCES,
        r#"{"web": true, "server_name": "Home server", "time_zone": "Europe/Berlin"}"#,
    )
    .expect("model")
}

fn dispatch(m: &mut Model, event: Value) -> Value {
    serde_json::from_str(&m.dispatch(&event.to_string()).expect("dispatch")).unwrap()
}

fn view(m: &Model) -> Value {
    serde_json::from_str(&m.view().expect("view")).unwrap()
}

#[test]
fn the_platform_decides_the_web_header_and_missing_fields_default() {
    let m = web_model();
    let v = view(&m);
    assert_eq!(v["header"]["server_name"], "Home server");
    assert_eq!(
        v["header"]["user_menu"],
        json!(["ApiTokens", "AccountSavedSearches", "SignOut"])
    );
    assert_eq!(
        v["header"]["languages"][0],
        json!({"language": "en", "selected": true})
    );
    let native = Model::new(SOURCES, "{}").unwrap();
    assert_eq!(view(&native)["header"], Value::Null);
}

#[test]
fn sources_become_sidebar_rows_with_their_kind() {
    let v = view(&web_model());
    let rows = v["sidebar"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["source"], "media");
    assert_eq!(rows[0]["kind"], "Server");
    assert_eq!(rows[0]["server"], "srv");
    assert_eq!(rows[0]["display_name"], "Media");
    assert_eq!(rows[1]["source"], "docs");
}

#[test]
fn local_search_is_off_by_default_so_no_row_has_a_toggle() {
    let v = view(&web_model());
    for row in v["sidebar"]["rows"].as_array().unwrap() {
        assert_eq!(row["search_locally"], Value::Null);
    }
    let on = Model::new(SOURCES, r#"{"web": true, "local_search": true}"#).unwrap();
    assert_ne!(
        view(&on)["sidebar"]["rows"][0]["search_locally"],
        Value::Null
    );
}

#[test]
fn an_event_returns_the_commands_it_caused() {
    let mut m = web_model();
    let commands = dispatch(&mut m, json!({"QueryChanged": "report"}));
    let commands = commands.as_array().unwrap();
    assert!(
        commands
            .iter()
            .any(|c| c["ScheduleServerPause"]["delay_ms"] == 400),
        "{commands:?}"
    );
    assert_eq!(view(&m)["query"], "report");
    // Drained: an event that does nothing returns nothing.
    assert_eq!(dispatch(&mut m, json!("SidebarToggled")), json!([]));
}

#[test]
fn a_server_search_carries_the_time_zone_and_order_and_its_page_shows_as_rows() {
    let mut m = web_model();
    dispatch(
        &mut m,
        json!({"SourceToggled": {"source": "docs", "checked": false}}),
    );
    dispatch(&mut m, json!({"QueryChanged": "report"}));
    let commands = dispatch(&mut m, json!("EnterPressed"));
    let start = commands
        .as_array()
        .unwrap()
        .iter()
        .find_map(|c| c.get("StartServerSearch"))
        .expect("StartServerSearch")
        .clone();
    assert_eq!(start["source"], "media");
    assert_eq!(start["query"], "report");
    assert_eq!(start["order"], "ranked");
    assert_eq!(start["time_zone"], "Europe/Berlin");
    let hit = json!({
        "database": "Media", "path": "/srv/media/report.txt", "type": "file",
        "size": 12, "folder_size": null, "entry_count": null, "mtime": 1700000000,
        "btime": null, "name_match_ranges": [[0, 6]], "path_match_ranges": [[11, 17]],
        "rank_class": "prefix"
    });
    dispatch(
        &mut m,
        json!({"ServerPageReceived": {
            "generation": start["generation"], "source": "media", "offset": 0,
            "hits": [hit], "total": 1, "capped": false
        }}),
    );
    dispatch(
        &mut m,
        json!({"ServerSearchFinished": {"generation": start["generation"], "source": "media"}}),
    );
    let v = view(&m);
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["source"], "media");
    assert_eq!(rows[0]["hit"]["path"], "/srv/media/report.txt");
    assert_eq!(rows[0]["hit"]["name"], "report.txt");
    assert_eq!(rows[0]["hit"]["name_match_ranges"], json!([[0, 6]]));
    assert_eq!(rows[0]["path_ranges"], json!([[11, 17]]));
    assert_eq!(v["status"]["id"], "status-hit-count");
    assert_eq!(v["status"]["args"]["count"], 1);
}

#[test]
fn the_sort_order_travels_as_json() {
    let mut m = web_model();
    dispatch(&mut m, json!({"QueryChanged": "report"}));
    dispatch(&mut m, json!({"ColumnClicked": "size"}));
    assert_eq!(view(&m)["sort"], json!({"key": "size", "direction": "asc"}));
}

#[test]
fn a_malformed_event_is_an_error_not_a_panic() {
    let mut m = web_model();
    assert!(m.dispatch("not json").is_err());
    assert!(m.dispatch(r#"{"NoSuchEvent": 1}"#).is_err());
    assert!(m.dispatch(r#"{"QueryChanged": 5}"#).is_err());
    // The model is untouched.
    assert_eq!(view(&m)["query"], "");
}

#[test]
fn bad_construction_input_is_an_error() {
    assert!(Model::new("nope", "{}").is_err());
    assert!(Model::new("[]", "nope").is_err());
    assert!(Model::new("[]", r#"{"language": "Klingon"}"#).is_err());
}

#[test]
fn update_times_are_unix_seconds() {
    let mut m = web_model();
    dispatch(
        &mut m,
        json!({"ServerAdminChanged": {"server": "srv", "admin": true}}),
    );
    dispatch(
        &mut m,
        json!({"UpdateProgressReported": {"source": "media", "report": {
            "progress": {"phase": "scanning", "files": 1, "folders": 1, "bytes": 1,
                "errors": 0, "recent_dir": "/a", "started": 1700000000},
            "previous_entries": null, "now": 1700000100}}}),
    );
    // 100 s of running: stopping needs a confirmation (over 60 s). Were the
    // times read as another unit, the Update would look just started.
    let v = view(&m);
    assert_eq!(
        v["sidebar"]["rows"][0]["update"]["stop_needs_confirmation"],
        true
    );
    dispatch(
        &mut m,
        json!({"UpdateFinished": {"source": "media", "outcome": "Succeeded", "now": 1700000009}}),
    );
}

#[test]
fn local_sources_are_rejected_on_the_web() {
    let local = r#"[{"id": "home"}]"#;
    assert!(Model::new(local, r#"{"web": true}"#).is_err());
    // `local_search` only unlocks Synced indexes of Server Databases.
    assert!(Model::new(local, r#"{"web": true, "local_search": true}"#).is_err());
    // Native hosts have local Databases.
    assert!(Model::new(local, "{}").is_ok());
}
