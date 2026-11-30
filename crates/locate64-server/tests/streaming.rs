//! Streaming mode of `/api/v1/search`: the NDJSON switch, the opt-out, the
//! Hit cap, the per-User concurrency limit and cancelling by closing the
//! request.
use crate::common;

use crate::support;

use locate64_core::Entry;
use locate64_server::{
    SearchHook, SearchSettings, Seed, SeedDatabase, SeedUser, Server, ServerOptions,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

struct Harness {
    _server: locate64_server::RunningServer,
    _fixtures: tempfile::TempDir,
    _state: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
    other: String,
}

/// A test hook that holds an evaluation until its request is cancelled (the
/// threshold ran out, or the client closed the connection). Sleeps in short
/// steps, for at most ten seconds.
fn hold_until_cancelled() -> Option<SearchHook> {
    Some(SearchHook(Arc::new(|cancel: &AtomicBool| {
        for _ in 0..2000 {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })))
}

/// Threshold 0 forces Streaming mode.
fn forced() -> SearchSettings {
    SearchSettings {
        stream_threshold: Duration::ZERO,
        ..SearchSettings::default()
    }
}

async fn harness(entries: Vec<Entry>, search: SearchSettings) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let index = fixtures.path().join("main.l64");
    std::fs::write(&index, common::bytes_of(entries, None)).unwrap();
    let server = Server::start(ServerOptions {
        search,
        ..ServerOptions::new(
            state.path().to_path_buf(),
            Seed {
                admin_password: Some("pw".into()),
                databases: vec![SeedDatabase {
                    name: "main".into(),
                    index_source: Some(index),
                    ..SeedDatabase::default()
                }],
                users: vec![SeedUser {
                    name: "pat".into(),
                    password: Some("pw2".into()),
                    disabled: None,
                    rules: Some(vec![locate64_server::SeedRule {
                        database: "main".into(),
                        path: None,
                        effect: locate64_server::Effect::Allow,
                        permission: locate64_server::Permission::Metadata,
                    }]),
                }],
                ..Seed::default()
            },
        )
    })
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let other = support::api_token_for(&http, &base, "pat", "pw2", "t").await;
    Harness {
        _server: server,
        _fixtures: fixtures,
        _state: state,
        http,
        base,
        admin,
        other,
    }
}

impl Harness {
    async fn send(&self, token: &str, body: Value) -> reqwest::Response {
        self.http
            .post(format!("{}/api/v1/search", self.base))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
    }
}

/// Reads an NDJSON body to its end.
async fn read_lines(mut r: reqwest::Response) -> Vec<Value> {
    let mut text = Vec::new();
    while let Some(chunk) = r.chunk().await.unwrap() {
        text.extend_from_slice(&chunk);
    }
    parse_lines(&text)
}

fn parse_lines(text: &[u8]) -> Vec<Value> {
    assert!(text.is_empty() || text.ends_with(b"\n"), "complete lines");
    text.split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_slice(l).unwrap())
        .collect()
}

fn hit_paths(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| l["type"] == "hits")
        .flat_map(|l| l["hits"].as_array().unwrap().iter())
        .map(|h| h["path"].as_str().unwrap().to_string())
        .collect()
}

fn many_files(n: usize) -> Vec<Entry> {
    let mut v = vec![common::dir("/m", 1)];
    v.extend((0..n).map(|i| common::file(&format!("/m/f{i:05}.dat"), i as u64, 2)));
    v
}

#[tokio::test]
async fn over_the_threshold_the_response_is_ndjson_with_header_batches_and_trailer() {
    let h = harness(many_files(2500), forced()).await;
    let r = h
        .send(
            &h.admin,
            json!({"query": "f*.dat", "sort": "size", "direction": "desc"}),
        )
        .await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "application/x-ndjson");
    assert_eq!(r.headers()["x-accel-buffering"], "no");
    let lines = read_lines(r).await;

    let header = &lines[0];
    assert_eq!(header["type"], "header");
    assert_eq!(header["mode"], "stream");
    assert_eq!(header["sort"], "size");
    assert_eq!(header["direction"], "desc");
    assert!(header["index_versions"]["main"].is_u64(), "{header}");

    let batches: Vec<&Value> = lines.iter().filter(|l| l["type"] == "hits").collect();
    assert!(!batches.is_empty());
    for b in &batches {
        let n = b["hits"].as_array().unwrap().len();
        assert!((1..=1000).contains(&n), "batch of {n}");
    }
    assert_eq!(hit_paths(&lines).len(), 2500);

    let trailer = lines.last().unwrap();
    assert_eq!(trailer["type"], "trailer");
    assert_eq!(trailer["total"], 2500);
    assert_eq!(trailer["capped"], false);
    assert_eq!(trailer["complete"], true);
    assert_eq!(trailer["warnings"], json!([]));
    // exactly one header first and one trailer last
    assert_eq!(lines.iter().filter(|l| l["type"] == "header").count(), 1);
    assert_eq!(lines.iter().filter(|l| l["type"] == "trailer").count(), 1);
}

#[tokio::test]
async fn a_stream_counts_calendar_dates_in_the_zone_the_request_names_and_in_utc_without_one() {
    let h = harness(
        vec![
            common::dir("/d", 1),
            common::file("/d/seen_as_15th_in_tokyo", 1, 1_699_999_980), // 2023-11-14 22:13Z
            common::file("/d/seen_as_16th_in_tokyo", 1, 1_700_062_200), // 2023-11-15 15:30Z
        ],
        forced(),
    )
    .await;
    let streamed = |body: Value| {
        let h = &h;
        async move {
            let reply = h.send(&h.admin, body).await;
            assert_eq!(reply.status(), 200);
            let lines = read_lines(reply).await;
            assert_eq!(lines[0]["mode"], "stream");
            hit_paths(&lines)
        }
    };
    assert_eq!(
        streamed(json!({"query": "modified:2023-11-15", "time_zone": "Asia/Tokyo"})).await,
        ["/d/seen_as_15th_in_tokyo"]
    );
    assert_eq!(
        streamed(json!({"query": "modified:2023-11-15"})).await,
        ["/d/seen_as_16th_in_tokyo"]
    );
}

#[tokio::test]
async fn the_streamed_hits_are_exactly_the_paged_result_for_the_same_query() {
    let h = harness(many_files(2500), forced()).await;
    let streamed = read_lines(h.send(&h.admin, json!({"query": "f*.dat"})).await).await;

    let paged = h
        .send(&h.admin, json!({"query": "f*.dat", "stream": false}))
        .await;
    let first: Value = paged.json().await.unwrap();
    let id = first["result_id"].as_str().unwrap();
    let mut expected: Vec<String> = Vec::new();
    for offset in [0, 1000, 2000] {
        let page: Value = h
            .http
            .get(format!("{}/api/v1/search/{id}?offset={offset}", h.base))
            .bearer_auth(&h.admin)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        expected.extend(
            page["hits"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h["path"].as_str().unwrap().to_string()),
        );
    }
    let got = hit_paths(&streamed);
    // no Hit is sent twice
    assert_eq!(got.iter().collect::<BTreeSet<_>>().len(), got.len());
    assert_eq!(
        got.into_iter().collect::<BTreeSet<_>>(),
        expected.into_iter().collect::<BTreeSet<_>>()
    );
}

#[tokio::test]
async fn opting_out_gets_json_pages_whatever_the_threshold() {
    let h = harness(many_files(30), forced()).await;
    let r = h
        .send(&h.admin, json!({"query": "f*.dat", "stream": false}))
        .await;
    assert_eq!(r.status(), 200);
    assert!(
        r.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    assert!(r.headers().get("x-accel-buffering").is_none());
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["total"], 30);
    assert_eq!(body["complete"], true);
}

#[tokio::test]
async fn a_search_that_finishes_within_the_threshold_is_plain_json() {
    let h = harness(
        many_files(30),
        SearchSettings {
            stream_threshold: Duration::from_secs(3600),
            ..SearchSettings::default()
        },
    )
    .await;
    let r = h.send(&h.admin, json!({"query": "f*.dat"})).await;
    assert!(
        r.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["total"], 30);
}

#[tokio::test]
async fn a_search_still_running_at_the_threshold_switches_to_a_stream() {
    // the paged evaluation is held until the threshold cancels it
    let h = harness(
        many_files(200),
        SearchSettings {
            stream_threshold: Duration::from_millis(1),
            before_paged_scan: hold_until_cancelled(),
            ..SearchSettings::default()
        },
    )
    .await;
    let r = h.send(&h.admin, json!({"query": "f*.dat"})).await;
    assert_eq!(r.headers()["content-type"], "application/x-ndjson");
    let lines = read_lines(r).await;
    assert_eq!(hit_paths(&lines).len(), 200);
    assert_eq!(lines.last().unwrap()["complete"], true);
}

#[tokio::test]
async fn a_capped_stream_says_so_in_its_trailer_and_is_not_complete() {
    let h = harness(
        many_files(300),
        SearchSettings {
            max_hits: 100,
            ..forced()
        },
    )
    .await;
    let lines = read_lines(h.send(&h.admin, json!({"query": "f*.dat"})).await).await;
    assert_eq!(hit_paths(&lines).len(), 100);
    let trailer = lines.last().unwrap();
    assert_eq!(trailer["total"], 100);
    assert_eq!(trailer["capped"], true);
    assert_eq!(trailer["complete"], false);
}

#[tokio::test]
async fn a_malformed_query_is_a_json_error_even_when_streaming() {
    let h = harness(many_files(3), forced()).await;
    let r = h.send(&h.admin, json!({"query": "db:nope"})).await;
    assert_eq!(r.status(), 400);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["code"], "invalid_query");
    assert!(body["position"].is_u64());
}

/// Waits for a search by `token` to be accepted again, which it is once the
/// Server has stopped the searches that held the User's slots.
async fn accepted_once_the_slots_are_freed(h: &Harness, token: &str) {
    support::until("the User's search slots were freed", || async {
        let r = h
            .send(token, json!({"query": "zzz-no-such-file", "stream": false}))
            .await;
        if r.status() == 200 {
            return true;
        }
        assert_eq!(r.status(), 429);
        false
    })
    .await;
}

#[tokio::test]
async fn searches_over_the_per_user_limit_are_refused_and_closing_a_stream_frees_its_slot() {
    let h = harness(
        many_files(10),
        SearchSettings {
            max_concurrent_searches_per_user: 1,
            // the stream is held after its header until the client leaves
            before_stream_scan: hold_until_cancelled(),
            ..forced()
        },
    )
    .await;
    // reads the header only: the evaluation is held, still running
    let mut first = h.send(&h.admin, json!({"query": "f*.dat"})).await;
    assert_eq!(first.status(), 200);
    first.chunk().await.unwrap().unwrap();

    let r = h.send(&h.admin, json!({"query": "f"})).await;
    assert_eq!(r.status(), 429);
    let err: Value = r.json().await.unwrap();
    assert_eq!(err["code"], "too_many_searches");
    assert_eq!(err["message_id"], "error-too-many-searches");
    assert_eq!(err["args"]["limit"], 1);

    // the limit is per User
    let other = h
        .send(&h.other, json!({"query": "f", "stream": false}))
        .await;
    assert_eq!(other.status(), 200);

    // closing the request cancels the evaluation, which frees the slot
    drop(first);
    accepted_once_the_slots_are_freed(&h, &h.admin).await;
}

#[tokio::test]
async fn a_finished_stream_frees_its_slot() {
    let h = harness(
        many_files(10),
        SearchSettings {
            max_concurrent_searches_per_user: 1,
            ..forced()
        },
    )
    .await;
    for _ in 0..3 {
        let lines = read_lines(h.send(&h.admin, json!({"query": "f*.dat"})).await).await;
        assert_eq!(lines.last().unwrap()["total"], 10);
    }
}

#[test]
fn the_threshold_and_the_per_user_limit_come_from_the_seed_file_or_variables() {
    let env_of = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    static BASE: [(&str, &str); 1] = [("LOCATE64_DATA_DIR", "/tmp/l64-x")];
    let defaults = ServerOptions::resolve(None, &env_of(&BASE)).unwrap().search;
    assert_eq!(defaults.stream_threshold, Duration::from_secs(1));
    assert_eq!(defaults.max_concurrent_searches_per_user, 4);

    let file = "stream_threshold_ms = 250\nmax_concurrent_searches_per_user = 2\n";
    let from_file = ServerOptions::resolve(Some(file), &env_of(&BASE))
        .unwrap()
        .search;
    assert_eq!(from_file.stream_threshold, Duration::from_millis(250));
    assert_eq!(from_file.max_concurrent_searches_per_user, 2);

    static VARS: [(&str, &str); 3] = [
        ("LOCATE64_DATA_DIR", "/tmp/l64-x"),
        ("LOCATE64_STREAM_THRESHOLD_MS", "0"),
        ("LOCATE64_MAX_CONCURRENT_SEARCHES_PER_USER", "7"),
    ];
    let from_env = ServerOptions::resolve(Some(file), &env_of(&VARS))
        .unwrap()
        .search;
    assert_eq!(from_env.stream_threshold, Duration::ZERO);
    assert_eq!(from_env.max_concurrent_searches_per_user, 7);
}
