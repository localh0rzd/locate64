//! The JSON boundary of the search-window model, tested natively: the same
//! functions the `#[wasm_bindgen]` wrappers call.
use locate64_core::MemoryChunkStore;
use locate64_wasm::sync::Engine;
use locate64_wasm::{ErrorList, Model};
use serde_json::{Value, json};

mod common;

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
        json!(["Account", "AccountSavedSearches", "SignOut"])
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

fn media_only() -> Model {
    let mut m = web_model();
    dispatch(
        &mut m,
        json!({"SourceToggled": {"source": "docs", "checked": false}}),
    );
    m
}

fn show_hits(m: &mut Model, hits: Value, elapsed_ms: u64) {
    dispatch(m, json!({"QueryChanged": "x"}));
    let commands = dispatch(m, json!("EnterPressed"));
    let g = commands
        .as_array()
        .unwrap()
        .iter()
        .find_map(|c| c.get("StartServerSearch"))
        .unwrap()["generation"]
        .clone();
    let total = hits.as_array().unwrap().len();
    dispatch(
        m,
        json!({"ServerPageReceived": {"generation": g, "source": "media", "offset": 0,
            "hits": hits, "total": total, "capped": false}}),
    );
    dispatch(
        m,
        json!({"SearchTimed": {"generation": g, "source": "media", "elapsed_ms": elapsed_ms}}),
    );
    dispatch(
        m,
        json!({"ServerSearchFinished": {"generation": g, "source": "media"}}),
    );
}

#[test]
fn rows_carry_the_texts_native_shows_so_the_ui_formats_nothing() {
    let mut m = media_only();
    let hit = |path: &str, kind: &str, size: Value, folder: Value, flags: Value| {
        json!({
            "database": "media", "path": path, "type": kind, "flags": flags, "size": size,
            "folder_size": folder, "entry_count": if folder.is_null() { Value::Null } else { json!(7) }, "mtime": 1700000000, "btime": null,
            "name_match_ranges": [], "path_match_ranges": [], "rank_class": "substring"
        })
    };
    show_hits(
        &mut m,
        json!([
            hit(
                "/a/photo.jpg",
                "file",
                json!(1536),
                Value::Null,
                json!({"hidden": true, "readonly": true})
            ),
            hit(
                "/a/dir",
                "dir",
                Value::Null,
                json!(5_368_709_120u64),
                json!({})
            ),
            hit("/a/.profile", "file", json!(10), Value::Null, json!({})),
            hit(
                "/a/link",
                "link",
                Value::Null,
                Value::Null,
                json!({"symlink": true})
            ),
        ]),
        1500,
    );
    let v = view(&m);
    let by_name = |name: &str| {
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["hit"]["name"] == name)
            .unwrap()["display"]
            .clone()
    };
    assert_eq!(
        by_name("photo.jpg"),
        json!({"size": "1.5 KiB", "ext": "jpg", "type": "file", "flags": "hidden, readonly"})
    );
    assert_eq!(
        by_name("dir"),
        json!({"size": "5.0 GiB", "ext": "", "type": "folder", "flags": ""})
    );
    assert_eq!(by_name(".profile")["ext"], "");
    assert_eq!(by_name(".profile")["size"], "10 B");
    assert_eq!(by_name("link")["type"], "link");
    assert_eq!(by_name("link")["size"], "");
    assert_eq!(v["elapsed_text"], "1.5 s");
}

#[test]
fn elapsed_time_reads_like_the_native_status_bar() {
    let mut m = media_only();
    let one = || {
        json!([{"database": "media", "path": "/a/x", "type": "file", "flags": {}, "size": 1,
            "folder_size": null, "entry_count": null, "mtime": 1, "btime": null,
            "name_match_ranges": [], "path_match_ranges": [], "rank_class": "substring"}])
    };
    show_hits(&mut m, one(), 59_940);
    assert_eq!(view(&m)["elapsed_text"], "59.9 s");
    let mut m = media_only();
    show_hits(&mut m, one(), 125_000);
    assert_eq!(view(&m)["elapsed_text"], "2 min 05 s");
    assert!(view(&web_model())["elapsed_text"].is_null());
}

#[test]
fn the_thumbnail_bucket_is_the_smallest_the_server_offers_that_holds_the_size() {
    let mut m = web_model();
    assert!(view(&m)["thumbnail_bucket"].is_null());
    dispatch(&mut m, json!({"ViewSwitched": "thumbnails"}));
    for (size, bucket) in [
        (48, 128),
        (128, 128),
        (129, 256),
        (256, 256),
        (257, 512),
        (320, 512),
    ] {
        dispatch(&mut m, json!({"ThumbnailSizeChanged": size}));
        assert_eq!(view(&m)["thumbnail_bucket"], bucket, "size {size}");
    }
}

#[test]
fn the_host_asks_which_keys_the_model_claims() {
    let m = web_model();
    let key = |k: Value, ctrl: bool| {
        json!({"KeyPressed": {"key": k, "modifiers": {"ctrl": ctrl, "shift": false, "alt": false, "meta": false}}}).to_string()
    };
    assert!(!m.claims_key(&key(json!({"Char": "v"}), true)).unwrap());
    assert!(m.claims_key(&key(json!({"Char": "l"}), true)).unwrap());
    assert!(m.claims_key(&key(json!("Down"), false)).unwrap());
    assert!(m.claims_key(r#"{"QueryChanged":"x"}"#).is_err());
    // Tab is the model's only with a suggestion; a character the field did not get is typed.
    assert!(!m.claims_key(&key(json!("Tab"), false)).unwrap());
    let outside = |k: Value| {
        json!({"KeyPressedOutsideQueryField": {"key": k, "modifiers": {"ctrl": false, "shift": false, "alt": false, "meta": false}}}).to_string()
    };
    assert!(m.claims_key(&outside(json!({"Char": "x"}))).unwrap());
    assert!(!m.claims_key(&outside(json!("Space"))).unwrap());
}

#[test]
fn the_selection_line_carries_its_total_size_worded() {
    let mut m = media_only();
    let hit = json!({
        "database": "media", "path": "/a/x.bin", "type": "file", "flags": {}, "size": 3 * 1024 * 1024,
        "folder_size": null, "entry_count": null, "mtime": 1, "btime": null,
        "name_match_ranges": [], "path_match_ranges": [], "rank_class": "substring"
    });
    show_hits(&mut m, json!([hit]), 10);
    dispatch(
        &mut m,
        json!({"HitClicked": {"hit": {"source": "media", "published_path": "/a/x.bin"}, "modifier": "Plain"}}),
    );
    let v = view(&m);
    assert_eq!(v["selection_status"]["id"], "status-selection");
    assert_eq!(v["selection_status"]["args"]["size_text"], "3.0 MiB");
}

#[test]
fn a_content_permission_change_travels_as_json_and_moves_download() {
    let mut m =
        Model::new(SOURCES, r#"{"web": true, "content_permission": false}"#).expect("model");
    show_hits(
        &mut m,
        json!([{
            "database": "media", "path": "/a/x.bin", "type": "file", "flags": {}, "size": 3,
            "folder_size": null, "entry_count": null, "mtime": 1, "btime": null,
            "name_match_ranges": [], "path_match_ranges": [], "rank_class": "substring"
        }]),
        1,
    );
    dispatch(
        &mut m,
        json!({"HitClicked": {"hit": {"source": "media", "published_path": "/a/x.bin"}, "modifier": "Plain"}}),
    );
    let download = |m: &Model| {
        view(m)["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["action"] == "Download")
            .unwrap()["enabled"]
            .clone()
    };
    assert_eq!(download(&m), false);
    dispatch(&mut m, json!({"ContentPermissionChanged": true}));
    assert_eq!(download(&m), true);
}

#[test]
fn the_phone_layout_is_a_platform_input_and_shows_as_sheets() {
    let mut m = Model::new(SOURCES, r#"{"web": true, "phone": true}"#).expect("model");
    let v = view(&m);
    assert_eq!(v["phone"], true);
    assert_eq!(
        v["focus"], "Results",
        "a phone does not open with the Query focused"
    );
    assert_eq!(v["sheet"], Value::Null);
    assert_eq!(v["sidebar"]["collapsed"], true);
    dispatch(&mut m, json!("SidebarToggled"));
    assert_eq!(view(&m)["sheet"], "Sources");
    dispatch(&mut m, json!("QueryBlurred"));
    dispatch(&mut m, json!("PreviewToggled"));
    assert_eq!(view(&m)["sheet"], "Preview");
    dispatch(&mut m, json!({"ViewSwitched": "details"}));
    assert_eq!(view(&m)["view_mode"], "list");
    assert_eq!(view(&m)["view_modes"], json!(["list", "thumbnails"]));
    // the layout can change under a running window
    dispatch(&mut m, json!({"PhoneLayoutChanged": false}));
    let v = view(&m);
    assert_eq!(v["phone"], false);
    assert_eq!(v["sheet"], Value::Null);
    assert_eq!(v["view_modes"], json!(["details", "list", "thumbnails"]));
    dispatch(&mut m, json!({"PhoneLayoutChanged": true}));
    dispatch(&mut m, json!("SidebarToggled"));
    dispatch(&mut m, json!({"SheetClosed": "Sources"}));
    assert_eq!(view(&m)["sheet"], Value::Null);
    // a desktop is not a phone
    assert_eq!(view(&web_model())["phone"], false);
}

// ---- the settings model ----

use locate64_wasm::SettingsModel;

fn settings_model() -> SettingsModel {
    let mut m = unstarted_settings_model();
    m.drain_commands().unwrap(); // what `new` asks of the host is tested on its own
    m
}

fn unstarted_settings_model() -> SettingsModel {
    SettingsModel::new(
        r#"{"web": true, "remap_servers": ["https://h.example"], "os_language": "de-AT"}"#,
    )
    .expect("settings model")
}

fn settings_dispatch(m: &mut SettingsModel, event: Value) -> Value {
    serde_json::from_str(&m.dispatch(&event.to_string()).expect("dispatch")).unwrap()
}

fn settings_view(m: &SettingsModel) -> Value {
    serde_json::from_str(&m.view().expect("view")).unwrap()
}

#[test]
fn the_settings_window_state_crosses_the_boundary() {
    let mut m = settings_model();
    assert_eq!(settings_view(&m)["window_state"], "");
    settings_dispatch(
        &mut m,
        json!({"WindowStateRestored": {"state": "q=a&cat=web-links"}}),
    );
    let view = settings_view(&m);
    assert_eq!(view["category"], "WebLinks");
    assert_eq!(view["window_state"], "cat=web-links");
    settings_dispatch(&mut m, json!("SettingsClosed"));
    assert_eq!(settings_view(&m)["window_state"], "");
}

#[test]
fn a_new_web_settings_model_asks_the_host_for_its_stored_state() {
    let mut m = unstarted_settings_model();
    let first: Value = serde_json::from_str(&m.drain_commands().unwrap()).unwrap();
    assert_eq!(
        first,
        json!([
            "LoadPreferences",
            "ListOwnTokens",
            {"LoadRemapRules": {"server": "https://h.example"}}
        ])
    );
    // asked once
    assert_eq!(m.drain_commands().unwrap(), "[]");
}

#[test]
fn the_web_settings_view_lists_the_non_native_sections() {
    let v = settings_view(&settings_model());
    assert_eq!(
        v["sections"],
        json!([
            "Appearance",
            "History",
            "OwnRules",
            "WebLinks",
            "Remap",
            "ApiTokens",
            "SavedSearches"
        ])
    );
}

#[test]
fn remap_rules_loaded_and_edited_are_stored_for_the_browser() {
    let mut m = settings_model();
    settings_dispatch(
        &mut m,
        json!({"RemapRulesLoaded": {"server": "https://h.example", "rules": [{"from": "/a", "to": "/mnt/a"}]}}),
    );
    let v = settings_view(&m);
    assert_eq!(v["remap"]["servers"][0]["rules"][0]["from"], "/a");
    let commands = settings_dispatch(
        &mut m,
        json!({"RemapRuleAdded": {"server": "https://h.example", "from": "/b", "to": "/mnt/b"}}),
    );
    assert_eq!(
        commands,
        json!([{"StoreRemapRules": {"server": "https://h.example", "rules": [
            {"from": "/a", "to": "/mnt/a"}, {"from": "/b", "to": "/mnt/b"}
        ]}}])
    );
}

#[test]
fn preferences_use_serde_shapes_the_host_can_store() {
    let mut m = settings_model();
    settings_dispatch(
        &mut m,
        json!({"PreferencesLoaded": {"theme": "Dark", "language": null, "history_limit": null}}),
    );
    assert_eq!(settings_view(&m)["appearance"]["theme"], "Dark");
    assert_eq!(settings_view(&m)["appearance"]["language"], "de");
    let commands = settings_dispatch(&mut m, json!({"LanguageChosen": "en"}));
    assert!(
        commands
            .as_array()
            .unwrap()
            .contains(&json!({"StorePreferences":
        {"theme": "Dark", "language": "en", "history_limit": null}}))
    );
}

#[test]
fn own_tokens_list_and_revoke() {
    let mut m = settings_model();
    settings_dispatch(
        &mut m,
        json!({"OwnTokensListed": [{"id": 4, "name": "laptop", "created": 1700000000}]}),
    );
    assert_eq!(
        settings_view(&m)["own_tokens"]["tokens"][0]["name"],
        "laptop"
    );
    let commands = settings_dispatch(&mut m, json!({"OwnTokenRevokeRequested": {"id": 4}}));
    assert_eq!(commands, json!([{"RevokeOwnToken": {"id": 4}}]));
}

#[test]
fn a_malformed_settings_event_throws_and_leaves_the_model_alone() {
    let mut m = settings_model();
    let before = m.view().unwrap();
    assert!(m.dispatch("{").is_err());
    assert!(m.dispatch(r#""NoSuchEvent""#).is_err());
    assert_eq!(m.view().unwrap(), before);
    assert!(SettingsModel::new("{").is_err());
}

#[test]
fn a_fingerprint_is_its_colon_text_in_json() {
    use locate64_core::Fingerprint;
    let text = (0..32)
        .map(|i| format!("{:02X}", i * 7))
        .collect::<Vec<_>>()
        .join(":");
    let fp: Fingerprint = serde_json::from_value(json!(text)).unwrap();
    assert_eq!(serde_json::to_value(&fp).unwrap(), json!(text));
    // any spelling parses; it is written back canonically
    let loose: Fingerprint =
        serde_json::from_value(json!(text.replace(':', "").to_lowercase())).unwrap();
    assert_eq!(serde_json::to_value(&loose).unwrap(), json!(text));
    assert!(serde_json::from_value::<Fingerprint>(json!("not a fingerprint")).is_err());
}

#[test]
fn the_transform_presets_come_from_core_with_their_ids() {
    let presets: Value =
        serde_json::from_str(&locate64_wasm::transform_presets().unwrap()).unwrap();
    assert_eq!(
        presets,
        json!([
            {"preset": "None", "id": null},
            {"preset": "AccentFolding", "id": "und-t-und-latn-d0-ascii"},
            {"preset": "Custom", "id": null},
        ])
    );
}

#[test]
fn local_hits_of_a_synced_index_reach_the_rows_with_folder_size_and_entry_count() {
    let mut engine = Engine::new();
    common::sync(
        &mut engine,
        "k",
        &common::nested_server(),
        Box::new(MemoryChunkStore::new()),
    );
    let mut m = Model::new(SOURCES, r#"{"web": true, "local_search": true}"#).unwrap();
    dispatch(
        &mut m,
        json!({"SourceToggled": {"source": "docs", "checked": false}}),
    );
    dispatch(
        &mut m,
        json!({"SearchLocallyRestored": {"source": "media", "age_secs": 5}}),
    );
    dispatch(&mut m, json!({"QueryChanged": "sub"}));
    let commands = dispatch(&mut m, json!("EnterPressed"));
    let run = commands
        .as_array()
        .unwrap()
        .iter()
        .find_map(|c| c.get("RunLocalSearch"))
        .expect("RunLocalSearch")
        .clone();
    let found = common::parse(
        engine
            .search("k", "sub", &run["order"].to_string(), 0, None, 10)
            .unwrap(),
    );
    dispatch(
        &mut m,
        json!({"LocalHitsReceived": {
            "generation": run["generation"], "source": "media",
            "hits": found["hits"], "capped": found["capped"]
        }}),
    );
    let v = view(&m);
    let rows = v["rows"].as_array().unwrap();
    let sub = rows
        .iter()
        .find(|r| r["hit"]["path"] == "/r/sub")
        .expect("the directory row");
    assert_eq!(sub["hit"]["folder_size"], 30);
    assert_eq!(sub["hit"]["entry_count"], 2);
}

#[test]
fn a_hit_link_is_routed_and_its_event_drives_the_window() {
    let routed: Value = serde_json::from_str(
        &locate64_wasm::hit_link_route("?db=media&path=%2Fa%20b%2F%231", "user", r#"["media"]"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(routed["route"], "open");
    assert_eq!(
        routed["link"],
        json!({"database": "media", "published_path": "/a b/#1"})
    );
    let mut m = web_model();
    dispatch(&mut m, json!({"HitLinkFollowed": {"link": routed["link"]}}));
    let v = view(&m);
    assert!(v["query"].as_str().unwrap().contains("regex:"));
    assert_eq!(v["hit_link_gone"], false);

    let gone: Value = serde_json::from_str(
        &locate64_wasm::hit_link_route("db=media&path=%2Fa", "user", "[]").unwrap(),
    )
    .unwrap();
    assert_eq!(gone["route"], "gone");
    let sign_in: Value = serde_json::from_str(
        &locate64_wasm::hit_link_route("db=media&path=%2Fa", "signed_out", "[]").unwrap(),
    )
    .unwrap();
    assert_eq!(sign_in["route"], "sign_in");
    dispatch(&mut m, json!("HitLinkGone"));
    assert_eq!(view(&m)["hit_link_gone"], true);
}

#[test]
fn the_viewer_events_and_field_cross_the_boundary() {
    let mut m = Model::new(
        SOURCES,
        r#"{"web": true, "content_permission": true, "time_zone": "Europe/Berlin"}"#,
    )
    .expect("model");
    dispatch(
        &mut m,
        json!({"SourceToggled": {"source": "docs", "checked": false}}),
    );
    let hit = json!({
        "database": "Media", "path": "/srv/media/beach.png", "type": "file",
        "size": 12, "folder_size": null, "entry_count": null, "mtime": 1700000000,
        "btime": null, "name_match_ranges": [], "path_match_ranges": [],
        "rank_class": "prefix"
    });
    show_hits(&mut m, json!([hit]), 1);
    assert_eq!(view(&m)["viewer_open"], false);
    // nothing is focused yet, so the Viewer stays closed
    dispatch(&mut m, json!("ViewerOpened"));
    assert_eq!(view(&m)["viewer_open"], false);
    dispatch(
        &mut m,
        json!({"HitClicked": {"hit": {"source": "media", "published_path": "/srv/media/beach.png"}, "modifier": "Plain"}}),
    );
    dispatch(&mut m, json!("ViewerOpened"));
    assert_eq!(view(&m)["viewer_open"], true);
    dispatch(&mut m, json!("ViewerClosed"));
    assert_eq!(view(&m)["viewer_open"], false);
}

#[test]
fn the_window_state_event_and_field_cross_the_boundary() {
    let mut m = Model::new(SOURCES, r#"{"web": true}"#).expect("model");
    dispatch(&mut m, json!("Opened"));
    assert_eq!(view(&m)["window_state"], "");
    dispatch(
        &mut m,
        json!({"WindowStateRestored": {"state": "q=beach&src=media&view=list"}}),
    );
    let v = view(&m);
    assert_eq!(v["query"], "beach");
    assert_eq!(v["window_state"], "q=beach&src=media&view=list");
    let checked: Vec<&Value> = v["sidebar"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["checked"] == true)
        .map(|r| &r["source"])
        .collect();
    assert_eq!(checked, [&json!("media")]);
}

#[test]
fn the_navigation_event_and_depth_field_cross_the_boundary() {
    let mut m = Model::new(SOURCES, r#"{"web": true}"#).expect("model");
    dispatch(&mut m, json!("Opened"));
    assert_eq!(view(&m)["navigation_depth"], 0);
    dispatch(
        &mut m,
        json!({"WindowStateNavigated": {"state": "q=beach&src=media&view=list"}}),
    );
    let v = view(&m);
    assert_eq!(v["query"], "beach");
    assert_eq!(v["navigation_depth"], 1);
    // the view settings of the entry are ignored
    assert_ne!(v["window_state"], "q=beach&src=media&view=list");
    dispatch(&mut m, json!({"WindowStateNavigated": {"state": ""}}));
    assert_eq!(view(&m)["navigation_depth"], 0);
}

/// An Error list file as the Server serves it.
fn error_list_bytes(lines: &str) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(
        lines.as_bytes(),
        ruzstd::encoding::CompressionLevel::Fastest,
    )
}

#[test]
fn the_error_list_model_reads_the_stored_bytes_and_serves_rows_as_json() {
    let bytes = error_list_bytes(
        "locate64-errors 1 18446744073709551615 2\n  /a/x: denied\n  /a/y: denied\n",
    );
    let mut m = ErrorList::new(&bytes).unwrap();
    assert_eq!((m.row_count(), m.error_count()), (2, 2));
    let rows: Value = serde_json::from_str(&m.rows(0, 10).unwrap()).unwrap();
    assert_eq!(rows[0]["kind"], "Group");
    assert_eq!(rows[0]["label"], "denied");
    assert_eq!(rows[0]["open"], true);
    assert_eq!(m.copy_all(), "/a/x: denied\n/a/y: denied\n");

    m.dispatch(&json!({"Toggle": {"id": rows[0]["id"]}}).to_string())
        .unwrap();
    assert_eq!(m.row_count(), 2 - 1);
    m.dispatch(r#"{"SetFilter":{"text":"/a/Y"}}"#).unwrap();
    assert_eq!(m.error_count(), 1);
    assert!(m.dispatch(r#"{"Nonsense":1}"#).is_err());
}

#[test]
fn what_is_not_an_error_list_makes_no_model() {
    assert!(ErrorList::new(b"text").is_err());
}
