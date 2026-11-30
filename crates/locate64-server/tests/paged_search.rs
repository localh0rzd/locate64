//! Paged Server search through `/api/v1/search`: sorting, result ids, pages,
//! expiry, cap and completeness.
use crate::common;

use crate::support;

use locate64_core::{Databases, Direction, Entry, Query, SearchContext, SearchOptions, SortKey};
use locate64_server::{
    Clock, ManualClock, SearchSettings, Seed, SeedDatabase, Server, ServerOptions, SystemClock,
};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

struct Harness {
    _server: locate64_server::RunningServer,
    state: tempfile::TempDir,
    _fixtures: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
}

fn write_index(dir: &Path, name: &str, entries: Vec<Entry>) -> std::path::PathBuf {
    let path = dir.join(format!("{name}.l64"));
    std::fs::write(&path, common::bytes_of(entries, None)).unwrap();
    path
}

async fn harness(databases: Vec<(&str, Vec<Entry>)>) -> Harness {
    harness_with(databases, SearchSettings::default(), Arc::new(SystemClock)).await
}

async fn harness_with(
    databases: Vec<(&str, Vec<Entry>)>,
    search: SearchSettings,
    clock: Arc<dyn Clock>,
) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let databases = databases
        .into_iter()
        .map(|(n, e)| SeedDatabase {
            name: n.into(),
            index_source: Some(write_index(fixtures.path(), n, e)),
            ..SeedDatabase::default()
        })
        .collect();
    let server = Server::start_with_clock(
        ServerOptions {
            search,
            ..ServerOptions::new(
                state.path().to_path_buf(),
                Seed {
                    admin_password: Some("pw".into()),
                    databases,
                    ..Seed::default()
                },
            )
        },
        clock,
    )
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    Harness {
        _server: server,
        state,
        _fixtures: fixtures,
        http,
        base,
        admin,
    }
}

impl Harness {
    async fn post(&self, body: Value) -> (u16, Value) {
        let r = self
            .http
            .post(format!("{}/api/v1/search", self.base))
            .bearer_auth(&self.admin)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap())
    }

    async fn page(&self, id: &str, offset: usize) -> (u16, Value) {
        let r = self
            .http
            .get(format!("{}/api/v1/search/{id}?offset={offset}", self.base))
            .bearer_auth(&self.admin)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap())
    }

    /// Replaces a Database's Index file the way an Update does: a new file
    /// renamed over the old one.
    fn update(&self, database: &str, entries: Vec<Entry>, version: u64) {
        let path = locate64_core::index_path(self.state.path(), database);
        let tmp = path.with_extension("l64.tmp");
        std::fs::write(&tmp, common::bytes_of_version(entries, version)).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
    }

    async fn search(&self, body: Value) -> Value {
        let (status, body) = self.post(body).await;
        assert_eq!(status, 200, "{body}");
        body
    }
}

fn paths(body: &Value) -> Vec<String> {
    body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap().to_string())
        .collect()
}

/// Names that differ in case and prefix, sizes, mtimes and some birth times
/// that tie, so that every sort has something to decide.
fn sort_fixture() -> Vec<Entry> {
    use common::{dir, file};
    let mut with_btime = file("/r/Alpha-report.txt", 50, 30);
    with_btime.btime = Some(500);
    let mut with_btime2 = file("/r/zeta-report.log", 5, 10);
    with_btime2.btime = Some(100);
    vec![
        dir("/r", 1),
        dir("/r/report-dir", 20),
        dir("/r/b", 2),
        file("/r/report", 70, 20),
        file("/r/my-report.pdf", 5, 40),
        file("/r/b/report.txt", 900, 10),
        file("/r/REPORT-final", 5, 5),
        with_btime,
        with_btime2,
        file("/r/b/other.txt", 1, 1),
    ]
}

#[tokio::test]
async fn ranked_order_and_every_column_sort_match_local_search_on_the_same_fixture() {
    let h = harness(vec![("main", sort_fixture())]).await;
    let local = Databases::new().with_index("main", common::index_of(sort_fixture()));
    let query = Query::parse("report").unwrap();
    let ctx = SearchContext::system_clock();
    let local_paths = |options: SearchOptions| -> Vec<String> {
        common::paths(&local.search(&query, &ctx, &options).unwrap().hits)
    };

    let ranked = h.search(json!({"query": "report"})).await;
    assert_eq!(paths(&ranked), local_paths(SearchOptions::new()));
    // a literal from the spec of Ranked order: exact name first
    assert_eq!(paths(&ranked)[0], "/r/report");

    let columns = [
        ("name", SortKey::Name),
        ("path", SortKey::Path),
        ("size", SortKey::Size),
        ("modified", SortKey::Modified),
        ("created", SortKey::Created),
    ];
    for (column, key) in columns {
        for (word, direction) in [
            ("asc", Direction::Ascending),
            ("desc", Direction::Descending),
        ] {
            let body = h
                .search(json!({"query": "report", "sort": column, "direction": word}))
                .await;
            assert_eq!(
                paths(&body),
                local_paths(SearchOptions::new().sort_by(key, direction)),
                "{column} {word}"
            );
        }
    }
    // the direction defaults to ascending
    let by_size = h.search(json!({"query": "report", "sort": "size"})).await;
    assert_eq!(
        paths(&by_size),
        local_paths(SearchOptions::new().sort_by(SortKey::Size, Direction::Ascending))
    );
}

#[tokio::test]
async fn an_empty_database_list_is_a_bad_request() {
    let h = harness(vec![("main", sort_fixture())]).await;
    let (status, err) = h.post(json!({"query": "report", "databases": []})).await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "invalid_request");
}

fn tokyo_fixture() -> Vec<Entry> {
    let file = |path: &str, mtime| common::file(path, 1, mtime);
    vec![
        common::dir("/d", 1),
        file("/d/seen_as_15th_in_tokyo", 1_699_999_980), // 2023-11-14 22:13Z
        file("/d/seen_as_16th_in_tokyo", 1_700_062_200), // 2023-11-15 15:30Z
    ]
}

#[tokio::test]
async fn calendar_dates_count_days_in_the_zone_the_request_names_and_in_utc_without_one() {
    let h = harness(vec![("main", tokyo_fixture())]).await;
    let tokyo = h
        .search(json!({"query": "modified:2023-11-15", "time_zone": "Asia/Tokyo"}))
        .await;
    assert_eq!(paths(&tokyo), ["/d/seen_as_15th_in_tokyo"]);
    let none = h.search(json!({"query": "modified:2023-11-15"})).await;
    assert_eq!(paths(&none), ["/d/seen_as_16th_in_tokyo"]);
}

#[tokio::test]
async fn an_unknown_time_zone_is_a_bad_request() {
    let h = harness(vec![("main", tokyo_fixture())]).await;
    let (status, err) = h
        .post(json!({"query": "modified:2023", "time_zone": "Mars/Olympus_Mons"}))
        .await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "invalid_request");
}

#[tokio::test]
async fn an_unknown_sort_column_or_direction_is_a_bad_request() {
    let h = harness(vec![("main", sort_fixture())]).await;
    for body in [
        json!({"query": "report", "sort": "colour"}),
        json!({"query": "report", "sort": "name", "direction": "sideways"}),
    ] {
        let (status, err) = h.post(body).await;
        assert_eq!(status, 400);
        assert_eq!(err["code"], "invalid_request");
    }
}

/// `n` files named `f0000.dat` ... in one directory.
fn many_files(n: usize) -> Vec<Entry> {
    let mut v = vec![common::dir("/m", 1)];
    v.extend((0..n).map(|i| common::file(&format!("/m/f{i:04}.dat"), i as u64, 2)));
    v
}

#[tokio::test]
async fn pages_hold_1000_hits_with_a_correct_total_and_later_pages_continue_page_one() {
    let h = harness(vec![("main", many_files(2500))]).await;
    let first = h.search(json!({"query": "f*.dat", "sort": "name"})).await;
    assert_eq!(first["total"], 2500);
    assert_eq!(first["complete"], true);
    assert_eq!(first["capped"], false);
    assert_eq!(first["offset"], 0);
    let id = first["result_id"].as_str().unwrap().to_string();
    let first_paths = paths(&first);
    assert_eq!(first_paths.len(), 1000);
    assert_eq!(first_paths[0], "/m/f0000.dat");

    let (status, second) = h.page(&id, 1000).await;
    assert_eq!(status, 200);
    assert_eq!(second["total"], 2500);
    assert_eq!(second["offset"], 1000);
    assert_eq!(paths(&second)[0], "/m/f1000.dat");
    let (_, third) = h.page(&id, 2000).await;
    assert_eq!(paths(&third).len(), 500);
    assert_eq!(paths(&third)[499], "/m/f2499.dat");
    let (_, beyond) = h.page(&id, 9000).await;
    assert!(paths(&beyond).is_empty());
    // the pages tile the whole sorted result with no gap or overlap
    let all: Vec<String> = [&first, &second, &third]
        .iter()
        .flat_map(|p| paths(p))
        .collect();
    let expected: Vec<String> = (0..2500).map(|i| format!("/m/f{i:04}.dat")).collect();
    assert_eq!(all, expected);
    // page 1 again, by offset, is the first page
    let (_, again) = h.page(&id, 0).await;
    assert_eq!(paths(&again), first_paths);
}

#[tokio::test]
async fn an_unknown_result_id_is_result_expired() {
    let h = harness(vec![("main", many_files(3))]).await;
    let (status, body) = h.page("no-such-result", 0).await;
    assert_eq!(status, 410);
    assert_eq!(body["code"], "result_expired");
    assert_eq!(body["message_id"], "error-result-expired");
}

#[tokio::test]
async fn after_an_update_old_result_ids_expire_with_a_distinct_error() {
    let h = harness(vec![("main", many_files(1500))]).await;
    let old = h.search(json!({"query": "f*.dat", "sort": "name"})).await;
    let old_id = old["result_id"].as_str().unwrap().to_string();
    let old_version = old["index_versions"]["main"].clone();
    assert_eq!(h.page(&old_id, 1000).await.0, 200);

    // an Update finishes: the Index now has fewer files, at a new version
    h.update("main", many_files(10), 99);
    let fresh = h.search(json!({"query": "f*.dat", "sort": "name"})).await;
    assert_eq!(fresh["total"], 10);
    assert_eq!(fresh["index_versions"]["main"], 99);
    assert_ne!(fresh["index_versions"]["main"], old_version);

    // pages never mix Index versions: the old result is over, the new one reads
    let (status, body) = h.page(&old_id, 1000).await;
    assert_eq!(status, 410);
    assert_eq!(body["code"], "result_expired");
    let fresh_id = fresh["result_id"].as_str().unwrap();
    assert_eq!(h.page(fresh_id, 0).await.0, 200);
}

#[tokio::test]
async fn results_are_evicted_least_recently_used_first_when_the_hit_budget_is_full() {
    let settings = SearchSettings {
        max_stored_hits: 25,
        ..SearchSettings::default()
    };
    let h = harness_with(
        vec![("main", many_files(10))],
        settings,
        Arc::new(SystemClock),
    )
    .await;
    // each result holds 10 Hits; two fit in 25
    let mut ids = Vec::new();
    for _ in 0..2 {
        let r = h.search(json!({"query": "f"})).await;
        ids.push(r["result_id"].as_str().unwrap().to_string());
    }
    // reading the first makes the second the least recently used
    assert_eq!(h.page(&ids[0], 0).await.0, 200);
    let r = h.search(json!({"query": "f"})).await;
    ids.push(r["result_id"].as_str().unwrap().to_string());
    assert_eq!(h.page(&ids[1], 0).await.0, 410);
    assert_eq!(h.page(&ids[0], 0).await.0, 200);
    assert_eq!(h.page(&ids[2], 0).await.0, 200);
}

#[tokio::test]
async fn a_result_larger_than_the_whole_budget_still_answers_page_one_but_is_not_kept() {
    let settings = SearchSettings {
        max_stored_hits: 5,
        ..SearchSettings::default()
    };
    let h = harness_with(
        vec![("main", many_files(10))],
        settings,
        Arc::new(SystemClock),
    )
    .await;
    let r = h.search(json!({"query": "f"})).await;
    assert_eq!(paths(&r).len(), 10);
    assert!(r["result_id"].is_null(), "{r}");
}

#[tokio::test]
async fn the_ttl_runs_from_creation_and_reading_a_page_does_not_extend_it() {
    let clock = Arc::new(ManualClock::new(1_000));
    let settings = SearchSettings {
        result_ttl: Duration::from_secs(60),
        ..SearchSettings::default()
    };
    let h = harness_with(vec![("main", many_files(3))], settings, clock.clone()).await;
    let r = h.search(json!({"query": "f"})).await;
    let id = r["result_id"].as_str().unwrap();
    clock.advance(Duration::from_secs(40));
    assert_eq!(h.page(id, 0).await.0, 200);
    clock.advance(Duration::from_secs(21));
    assert_eq!(h.page(id, 0).await.0, 410);
}

#[tokio::test]
async fn a_huge_ttl_does_not_overflow() {
    let clock = Arc::new(ManualClock::new(1_000));
    let settings = SearchSettings {
        result_ttl: Duration::MAX,
        ..SearchSettings::default()
    };
    let h = harness_with(vec![("main", many_files(3))], settings, clock).await;
    let r = h.search(json!({"query": "f"})).await;
    assert_eq!(h.page(r["result_id"].as_str().unwrap(), 0).await.0, 200);
}

fn other_tree() -> Vec<Entry> {
    use common::{dir, file};
    vec![
        dir("/o", 1),
        file("/o/a-report.txt", 4, 3),
        file("/o/zz-report.txt", 40, 4),
    ]
}

#[tokio::test]
async fn several_databases_merge_into_one_ordered_result_and_can_be_selected() {
    let main = vec![
        common::dir("/r", 1),
        common::file("/r/b-report.txt", 5, 2),
        common::file("/r/y-report.txt", 50, 2),
    ];
    let h = harness(vec![("main", main.clone()), ("other", other_tree())]).await;

    let both = h.search(json!({"query": "report", "sort": "name"})).await;
    assert_eq!(
        paths(&both),
        [
            "/o/a-report.txt",
            "/r/b-report.txt",
            "/r/y-report.txt",
            "/o/zz-report.txt"
        ]
    );
    assert_eq!(both["total"], 4);
    let dbs: Vec<&str> = both["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["database"].as_str().unwrap())
        .collect();
    assert_eq!(dbs, ["other", "main", "main", "other"]);

    let only = h
        .search(
            json!({"query": "report", "databases": ["other"], "sort": "size", "direction": "desc"}),
        )
        .await;
    assert_eq!(paths(&only), ["/o/zz-report.txt", "/o/a-report.txt"]);
    assert_eq!(only["total"], 2);

    let (status, err) = h
        .post(json!({"query": "report", "databases": ["nope"]}))
        .await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "unknown_database");
}

#[tokio::test]
async fn ranked_order_merges_databases_by_class_then_path() {
    let main = vec![
        common::dir("/r", 1),
        common::file("/r/report", 1, 2),
        common::file("/r/x-report", 1, 2),
    ];
    let other = vec![
        common::dir("/o", 1),
        common::file("/o/report-a", 1, 2),
        common::file("/o/report", 1, 2),
    ];
    let h = harness(vec![("main", main), ("other", other)]).await;
    let body = h.search(json!({"query": "report"})).await;
    // exact names first (by path), then prefix, then substring
    assert_eq!(
        paths(&body),
        ["/o/report", "/r/report", "/o/report-a", "/r/x-report"]
    );
    let classes: Vec<&str> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["rank_class"].as_str().unwrap())
        .collect();
    assert_eq!(classes, ["exact", "exact", "prefix", "substring"]);
}

#[tokio::test]
async fn a_low_cap_marks_the_result_capped_and_incomplete_otherwise_it_is_complete() {
    let settings = SearchSettings {
        max_hits: 5,
        ..SearchSettings::default()
    };
    let h = harness_with(
        vec![("main", many_files(20))],
        settings,
        Arc::new(SystemClock),
    )
    .await;
    let capped = h.search(json!({"query": "f*.dat", "sort": "name"})).await;
    assert_eq!(capped["capped"], true);
    assert_eq!(capped["complete"], false);
    assert_eq!(capped["total"], 5);
    assert_eq!(
        paths(&capped),
        [
            "/m/f0000.dat",
            "/m/f0001.dat",
            "/m/f0002.dat",
            "/m/f0003.dat",
            "/m/f0004.dat"
        ]
    );
    // exactly at the cap is not capped
    let exact = h.search(json!({"query": "f*.dat size:<5"})).await;
    assert_eq!(exact["total"], 5);
    assert_eq!(exact["capped"], false);
    assert_eq!(exact["complete"], true);
}

#[tokio::test]
async fn a_malformed_query_returns_a_structured_error_with_its_position() {
    let h = harness(vec![("main", many_files(3))]).await;
    let (status, err) = h.post(json!({"query": "f size:>"})).await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "invalid_query");
    assert_eq!(err["status"], 400);
    assert!(err["message_id"].is_string());
    assert!(err["position"].is_u64(), "{err}");
}

#[tokio::test]
async fn a_result_id_is_useless_to_another_user_and_ends_when_rules_change() {
    let h = harness(vec![("main", many_files(3))]).await;
    let create = |name: &str| {
        h.http
            .post(format!("{}/api/v1/users", h.base))
            .bearer_auth(&h.admin)
            .json(&json!({"name": name, "password": format!("{name}-pw")}))
            .send()
    };
    assert_eq!(create("kid").await.unwrap().status(), 201);
    assert_eq!(create("pal").await.unwrap().status(), 201);
    let kid = support::api_token_for(&h.http, &h.base, "kid", "kid-pw", "t").await;
    let pal = support::api_token_for(&h.http, &h.base, "pal", "pal-pw", "t").await;
    let rule = h
        .http
        .post(format!("{}/api/v1/users/kid/rules", h.base))
        .bearer_auth(&h.admin)
        .json(&json!({"database": "main", "path": null, "effect": "allow"}))
        .send()
        .await
        .unwrap();
    assert_eq!(rule.status(), 201);
    let rule_id = rule.json::<Value>().await.unwrap()["id"].as_i64().unwrap();

    let first: Value = h
        .http
        .post(format!("{}/api/v1/search", h.base))
        .bearer_auth(&kid)
        .json(&json!({"query": "f"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = first["result_id"].as_str().unwrap();
    let get = |token: &str| {
        h.http
            .get(format!("{}/api/v1/search/{id}", h.base))
            .bearer_auth(token)
            .send()
    };
    assert_eq!(get(&kid).await.unwrap().status(), 200);
    // another User, even the Admin, cannot read it
    assert_eq!(get(&pal).await.unwrap().status(), 410);
    assert_eq!(get(&h.admin).await.unwrap().status(), 410);
    // revoking the grant takes effect on the next page request
    let del = h
        .http
        .delete(format!("{}/api/v1/users/kid/rules/{rule_id}", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert!(del.status().is_success());
    assert_eq!(get(&kid).await.unwrap().status(), 410);
}

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |k| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
}

#[test]
fn the_cap_and_result_ttl_come_from_the_seed_file_or_locate64_variables() {
    let base = [("LOCATE64_DATA_DIR", "/tmp/l64-x")];
    let defaults = ServerOptions::resolve(None, &env_of(&base)).unwrap().search;
    assert_eq!(defaults.max_hits, 1_000_000);

    let file = "max_hits = 50\nresult_ttl_seconds = 7\nmax_stored_hits = 80\n";
    let from_file = ServerOptions::resolve(Some(file), &env_of(&base))
        .unwrap()
        .search;
    assert_eq!(from_file.max_hits, 50);
    assert_eq!(from_file.result_ttl, Duration::from_secs(7));
    assert_eq!(from_file.max_stored_hits, 80);

    let vars = [
        ("LOCATE64_DATA_DIR", "/tmp/l64-x"),
        ("LOCATE64_MAX_HITS", "9"),
        ("LOCATE64_RESULT_TTL_SECONDS", "3"),
        ("LOCATE64_MAX_STORED_HITS", "81"),
    ];
    let from_env = ServerOptions::resolve(Some(file), &env_of(&vars))
        .unwrap()
        .search;
    assert_eq!(from_env.max_hits, 9);
    assert_eq!(from_env.result_ttl, Duration::from_secs(3));
    assert_eq!(from_env.max_stored_hits, 81);

    // a store smaller than one capped result could never keep it
    let small = [
        ("LOCATE64_DATA_DIR", "/tmp/l64-x"),
        ("LOCATE64_MAX_HITS", "100"),
        ("LOCATE64_MAX_STORED_HITS", "99"),
    ];
    let err = ServerOptions::resolve(None, &env_of(&small))
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("max_stored_hits") && err.contains("max_hits"),
        "{err}"
    );
    // a cap above the default budget needs a budget set too
    let big_cap = [
        ("LOCATE64_DATA_DIR", "/tmp/l64-x"),
        ("LOCATE64_MAX_HITS", "3000000"),
    ];
    assert!(ServerOptions::resolve(None, &env_of(&big_cap)).is_err());

    let bad = [
        ("LOCATE64_DATA_DIR", "/tmp/l64-x"),
        ("LOCATE64_MAX_HITS", "lots"),
    ];
    assert!(ServerOptions::resolve(None, &env_of(&bad)).is_err());
}
