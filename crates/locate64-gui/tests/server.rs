//! Server search through the host glue, against a scripted fake Server.

use locate64_core::search_window::ServerHitLink;
use locate64_core::search_window::{
    Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source,
    SourceHealth, SourceKind,
};
use locate64_core::{Config, Direction, HitLink, Order, SortKey, TokenStorage, server_source_id};
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::{
    CancelSignal, Method, Request, Response, ServerSearcher, StreamReply, TokenStore, Transport,
};
use locate64_gui::server::{CopyOrder, TransportError};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const URL: &str = "http://srv.test";

/// A path and the NDJSON lines its answer delivers.
type StreamScript = Vec<(String, Vec<String>)>;
type Script = Vec<(Method, String, Result<Response, TransportError>)>;

/// Answers each request from a script of (method, path-and-query, response) and
/// records every request it sees.
#[derive(Clone, Default)]
struct FakeServer {
    script: Arc<Mutex<Script>>,
    seen: Arc<Mutex<Vec<Request>>>,
    /// NDJSON bodies by path: the lines a streaming answer delivers.
    streams: Arc<Mutex<StreamScript>>,
    /// How many lines the host read from streaming answers.
    lines_read: Arc<Mutex<usize>>,
    /// Keep the connection open and silent after the lines, until cancelled.
    hang: Arc<std::sync::atomic::AtomicBool>,
    /// A silent stream was ended by the cancel signal.
    released_by_cancel: Arc<std::sync::atomic::AtomicBool>,
}

impl FakeServer {
    fn stream(&self, path: &str, lines: Vec<Value>) -> &Self {
        self.streams
            .lock()
            .unwrap()
            .push((path.into(), lines.iter().map(|l| l.to_string()).collect()));
        self
    }
    fn on(&self, method: Method, path: &str, body: Value) -> &Self {
        self.reply(
            method,
            path,
            Ok(Response {
                status: 200,
                body,
                cookie: None,
                retry_after: None,
            }),
        )
    }
    fn reply(&self, method: Method, path: &str, r: Result<Response, TransportError>) -> &Self {
        self.script.lock().unwrap().push((method, path.into(), r));
        self
    }
    fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl Transport for FakeServer {
    fn send_streaming(
        &self,
        request: &Request,
        cancel: &CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<StreamReply, TransportError> {
        let path = request.url.strip_prefix(URL).unwrap_or(&request.url);
        let lines = self
            .streams
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, l)| l.clone());
        let Some(lines) = lines else {
            return self.send(request).map(StreamReply::Json);
        };
        self.seen.lock().unwrap().push(request.clone());
        for line in lines {
            *self.lines_read.lock().unwrap() += 1;
            if !on_line(&line) {
                break;
            }
        }
        if self.hang.load(std::sync::atomic::Ordering::SeqCst) {
            // A Server that goes quiet: only closing the request ends this.
            let cancelled = cancel.wait_timeout(std::time::Duration::from_secs(10));
            self.released_by_cancel
                .store(cancelled, std::sync::atomic::Ordering::SeqCst);
            if cancelled {
                return Ok(StreamReply::Cancelled);
            }
        }
        Ok(StreamReply::Lines)
    }

    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        self.seen.lock().unwrap().push(request.clone());
        let path = request.url.strip_prefix(URL).unwrap_or(&request.url);
        self.script
            .lock()
            .unwrap()
            .iter()
            .find(|(m, p, _)| *m == request.method && p == path)
            .map(|(_, _, r)| r.clone())
            .unwrap_or(Err("connection refused".into()))
    }
}

struct Tokens;
impl TokenStore for Tokens {
    fn token(&self, _: &str, _: TokenStorage) -> Option<String> {
        Some("tok123".into())
    }
}

fn config() -> Config {
    Config::parse(&format!(
        "[servers.'{URL}']\nusername = 'ann'\ntoken_id = 7\ntoken_storage = 'file'\n"
    ))
    .unwrap()
}

fn hit(path: &str, size: u64) -> Value {
    json!({
        "database": "media", "path": path, "name": path.rsplit('/').next().unwrap(),
        "type": "file", "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
        "size": size, "folder_size": null, "entry_count": null, "mtime": 0, "btime": null,
        "name_match_ranges": [], "path_match_ranges": [], "matched_via_folded_name": false,
        "folded_name": null, "rank_class": "substring"
    })
}

fn page(id: &str, offset: u64, hits: Vec<Value>, total: u64) -> Value {
    json!({"result_id": id, "offset": offset, "hits": hits, "total": total, "capped": false,
           "complete": true, "warnings": [], "index_versions": {}})
}

fn databases(names: &[&str]) -> Value {
    Value::Array(names.iter().map(|n| json!({"name": n})).collect())
}

fn searcher(fake: &FakeServer) -> ServerSearcher {
    ServerSearcher::discover(&config(), &Tokens, Box::new(fake.clone()))
}

/// Plays the host for the Server side: runs every Server command to the end.
fn settle(w: &mut SearchWindow, s: &ServerSearcher) {
    let mut pending = w.drain_commands();
    while let Some(cmd) = pending.pop() {
        let mut events = Vec::new();
        match cmd {
            Cmd::ScheduleDebounce { generation, .. } => {
                events.push(Ev::DebounceElapsed { generation })
            }
            Cmd::ScheduleWork {} => events.push(Ev::WorkTick),
            Cmd::ScheduleServerPause { generation, .. } => {
                events.push(Ev::ServerPauseElapsed { generation })
            }
            Cmd::StartServerSearch {
                generation,
                source,
                query,
                order,
                time_zone,
            } => s.run(
                generation,
                &source,
                &query,
                order,
                time_zone.as_deref(),
                &mut |e| events.push(e),
            ),
            Cmd::CancelServerSearch { generation, source } => s.cancel(generation, &source),
            // This host has no local Sources; selection actions are not exercised.
            Cmd::RunLocalSearch { .. }
            | Cmd::CheckPathsExist { .. }
            | Cmd::Open { .. }
            | Cmd::OpenFolder { .. }
            | Cmd::OpenWith { .. }
            | Cmd::CopyToClipboard { .. }
            | Cmd::CopyAsFile { .. }
            | Cmd::DragOut { .. }
            | Cmd::ShellMenu { .. }
            | Cmd::Download { .. }
            | Cmd::CopyLink { .. }
            | Cmd::CopyHitLinks { .. }
            | Cmd::OpenUrl { .. }
            | Cmd::AddWebLink { .. }
            | Cmd::OpenAddFolder { .. }
            | Cmd::AppendHistory { .. }
            | Cmd::StoreHistory { .. }
            | Cmd::ScheduleHistoryPause { .. }
            | Cmd::SaveSearch { .. }
            | Cmd::LoadViewSettings { .. }
            | Cmd::LoadAccountSavedSearches { .. }
            | Cmd::PersistViewSettings { .. }
            // TODO(search-window/16): web-only commands, never sent to the native GUI.
            | Cmd::EstimateStorage { .. }
            | Cmd::LookUpExportSize { .. }
            | Cmd::PersistSearchLocally { .. }
            | Cmd::SyncSource { .. }
            | Cmd::CancelSync { .. }
            | Cmd::DiscardSyncedIndex { .. }
            | Cmd::SetLanguage { .. }
            | Cmd::UserMenuAction { .. }
            | Cmd::SignInForHitLink { .. }
            | Cmd::OpenSettings { .. } => {}
            // Syncs run in the host service (sync_host.rs), not in this test host.
            Cmd::SyncNow { .. } => {}
            // Updates run in the host service (update_host.rs), not in this test host.
            Cmd::StartUpdate { .. } | Cmd::StopUpdate { .. } | Cmd::NotifyUpdate { .. } => {}
        }
        for e in events {
            w.send(e);
        }
        pending.extend(w.drain_commands());
    }
}

#[test]
fn discovery_makes_one_server_source_per_visible_database() {
    let fake = FakeServer::default();
    fake.on(
        Method::Get,
        "/api/v1/databases",
        databases(&["media", "docs"]),
    );
    let sources = searcher(&fake).sources();
    assert_eq!(sources.len(), 2);
    assert_eq!(
        sources[0],
        Source::server(server_source_id(URL, "media").as_str(), URL, "media")
    );
    assert_eq!(fake.seen()[0].timeout, std::time::Duration::from_secs(5));
    assert_eq!(fake.seen()[0].token, "tok123");
}

#[test]
fn refreshing_the_databases_adds_and_removes_sources() {
    let fake = FakeServer::default();
    fake.on(
        Method::Get,
        "/api/v1/databases",
        databases(&["media", "docs"]),
    );
    let s = searcher(&fake);
    fake.script.lock().unwrap().clear();
    fake.on(
        Method::Get,
        "/api/v1/databases",
        databases(&["docs", "new"]),
    );

    let (guest, listed) = s.refresh_databases(URL).expect("a list");
    assert!(!guest);

    let names: Vec<&str> = listed.iter().map(|d| d.display_name.as_str()).collect();
    assert_eq!(names, ["docs", "new"]);
    assert_eq!(listed[1].id, server_source_id(URL, "new"));
    assert_eq!(
        s.sources(),
        [
            Source::server(server_source_id(URL, "docs").as_str(), URL, "docs"),
            Source::server(server_source_id(URL, "new").as_str(), URL, "new"),
        ]
    );
    assert!(s.content(&server_source_id(URL, "new")).is_some());
    assert!(s.content(&server_source_id(URL, "media")).is_none());

    // a Server that does not answer leaves the Sources as they were
    fake.script.lock().unwrap().clear();
    assert!(s.refresh_databases(URL).is_none());
    assert_eq!(s.sources().len(), 2);
    assert!(s.refresh_databases("http://other").is_none());
}

#[test]
fn an_unreachable_server_adds_no_sources() {
    let fake = FakeServer::default();
    assert!(searcher(&fake).sources().is_empty());
}

/// The Server at `url` with these Databases marked for syncing.
fn config_with_synced(url: &str, databases: &[&str]) -> String {
    let mut text =
        format!("[servers.'{url}']\nusername = 'ann'\ntoken_id = 7\ntoken_storage = 'file'\n");
    for d in databases {
        text.push_str(&format!("[servers.'{url}'.synced.{d}]\n"));
    }
    text
}

fn discover_text(text: &str, fake: &FakeServer) -> ServerSearcher {
    ServerSearcher::discover(
        &Config::parse(text).unwrap(),
        &Tokens,
        Box::new(fake.clone()),
    )
}

fn status(code: u16) -> Result<Response, TransportError> {
    Ok(Response {
        status: code,
        body: Value::Null,
        cookie: None,
        retry_after: None,
    })
}

fn unreachable_ids(s: &ServerSearcher) -> Vec<String> {
    s.unreachable_events()
        .into_iter()
        .map(|e| match e {
            Ev::SourceHealthChanged {
                source,
                health: SourceHealth::Unreachable,
            } => source.as_str().to_string(),
            other => panic!("not an unreachable event: {other:?}"),
        })
        .collect()
}

#[test]
fn a_server_with_no_answer_keeps_its_synced_databases_as_unreachable_sources() {
    let fake = FakeServer::default();
    let s = discover_text(&config_with_synced(URL, &["docs", "media"]), &fake);
    let expected = [
        server_source_id(URL, "docs").as_str().to_string(),
        server_source_id(URL, "media").as_str().to_string(),
    ];
    assert_eq!(
        s.sources(),
        [
            Source::server(&expected[0], URL, "docs").marked_for_sync(),
            Source::server(&expected[1], URL, "media").marked_for_sync()
        ]
    );
    assert_eq!(unreachable_ids(&s), expected);
    assert_eq!(s.server_urls(), [URL]);
    assert_eq!(pairs(&s), [(URL.to_string(), "tok123".to_string())]);
    assert!(s.is_unreachable(URL));
}

#[test]
fn a_5xx_counts_as_no_answer() {
    let fake = FakeServer::default();
    fake.reply(Method::Get, "/api/v1/databases", status(503));
    let s = discover_text(&config_with_synced(URL, &["media"]), &fake);
    assert_eq!(s.sources().len(), 1);
    assert_eq!(unreachable_ids(&s).len(), 1);
}

#[test]
fn a_refusal_adds_no_sources_and_no_connection() {
    for code in [401, 403] {
        let fake = FakeServer::default();
        fake.reply(Method::Get, "/api/v1/databases", status(code));
        let s = discover_text(&config_with_synced(URL, &["media"]), &fake);
        assert!(s.sources().is_empty(), "{code}");
        assert!(s.connections().is_empty(), "{code}");
        assert!(s.unreachable_events().is_empty(), "{code}");
    }
}

#[test]
fn a_200_that_is_not_a_list_of_databases_counts_as_no_answer() {
    // a captive portal or a broken body
    for body in [
        json!("<html>login</html>"),
        json!({"error": "x"}),
        Value::Null,
    ] {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", body);
        let s = discover_text(&config_with_synced(URL, &["media"]), &fake);
        assert_eq!(s.sources().len(), 1);
        assert_eq!(unreachable_ids(&s).len(), 1);
        assert!(s.is_unreachable(URL));
    }
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", json!("<html>"));
    assert!(
        discover_text(&config_with_synced(URL, &[]), &fake)
            .sources()
            .is_empty()
    );
}

#[test]
fn an_unreachable_server_with_nothing_marked_adds_no_sources_but_is_kept_to_be_asked_again() {
    let fake = FakeServer::default();
    let s = discover_text(&config_with_synced(URL, &[]), &fake);
    assert!(s.sources().is_empty());
    assert_eq!(s.connections().len(), 1);
}

#[test]
fn a_reachable_server_is_not_unreachable_and_lists_its_own_databases() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    let s = discover_text(&config_with_synced(URL, &["docs"]), &fake);
    assert_eq!(s.sources().len(), 1);
    assert!(s.unreachable_events().is_empty());
    assert!(!s.is_unreachable(URL));
}

#[test]
fn only_the_databases_marked_for_syncing_are_marked_sources() {
    let fake = FakeServer::default();
    fake.on(
        Method::Get,
        "/api/v1/databases",
        databases(&["docs", "media"]),
    );
    let s = discover_text(&config_with_synced(URL, &["docs"]), &fake);
    assert_eq!(
        s.sources(),
        [
            Source::server(server_source_id(URL, "docs").as_str(), URL, "docs").marked_for_sync(),
            Source::server(server_source_id(URL, "media").as_str(), URL, "media"),
        ]
    );
}

#[test]
fn a_guest_servers_sources_are_never_marked_even_if_the_config_names_some() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    let text =
        format!("[servers.'{URL}']\nusername = ''\nguest = true\n[servers.'{URL}'.synced.media]\n");
    let s = discover_text(&text, &fake);
    assert_eq!(
        s.sources(),
        [Source::server(server_source_id(URL, "media").as_str(), URL, "media").as_guest()]
    );
}

#[test]
fn reachable_and_unreachable_servers_keep_config_order() {
    let (up, down) = ("http://up.test", "http://down.test");
    let text = format!(
        "{}{}{}",
        config_with_synced(down, &["a"]),
        config_with_synced(up, &["b"]),
        config_with_synced("http://down2.test", &["c"]),
    );
    // the fake answers by path only; make the "down" Servers refuse by URL
    struct ByHost;
    impl Transport for ByHost {
        fn send(&self, request: &Request) -> Result<Response, TransportError> {
            if request.url.starts_with("http://up.test") {
                Ok(Response {
                    status: 200,
                    body: databases(&["listed"]),
                    cookie: None,
                    retry_after: None,
                })
            } else {
                Err("refused".into())
            }
        }
    }
    let s = ServerSearcher::discover(&Config::parse(&text).unwrap(), &Tokens, Box::new(ByHost));
    // config order is the Servers' URL order, whichever answered
    let mut urls = [down, up, "http://down2.test"];
    urls.sort();
    let name = |u: &str| match u {
        "http://down.test" => "a",
        "http://up.test" => "listed",
        _ => "c",
    };
    let expected: Vec<Source> = urls
        .iter()
        .map(|u| {
            let source = Source::server(server_source_id(u, name(u)).as_str(), *u, name(u));
            // the down Servers' Databases are the marked ones; the up Server lists others
            if *u == up {
                source
            } else {
                source.marked_for_sync()
            }
        })
        .collect();
    assert_eq!(s.sources(), expected);
    assert_eq!(unreachable_ids(&s).len(), 2);
}

#[test]
fn a_signed_out_server_is_not_contacted() {
    let fake = FakeServer::default();
    let config = Config::parse(&format!("[servers.'{URL}']\nusername = 'ann'\n")).unwrap();
    let s = ServerSearcher::discover(&config, &Tokens, Box::new(fake.clone()));
    assert!(s.sources().is_empty());
    assert!(fake.seen().is_empty());
}

#[test]
fn a_typing_pause_fetches_every_page_and_shows_server_hits_with_the_source_column() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/m/a.mkv", 5), hit("/m/b.mkv", 6)], 3),
    );
    fake.on(
        Method::Get,
        "/api/v1/search/r1?offset=2",
        page("r1", 2, vec![hit("/m/c.mkv", 7)], 3),
    );
    let s = searcher(&fake);
    let mut w = SearchWindow::new(s.sources(), Platform::default());

    w.send(Ev::QueryChanged("mkv".into()));
    settle(&mut w, &s);

    let view = w.view();
    assert_eq!(view.rows.len(), 3);
    assert!(
        view.rows
            .iter()
            .all(|r| r.source == server_source_id(URL, "media"))
    );
    let search = &fake.seen()[1];
    assert_eq!(
        search.body,
        Some(json!({"query": "mkv", "databases": ["media"], "sort": "ranked"}))
    );
    assert_eq!(search.token, "tok123");
    assert_eq!(fake.seen().len(), 3, "databases, first page, second page");
}

#[test]
fn an_unreachable_server_during_search_raises_the_warning_and_keeps_the_sidebar_row() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    let s = searcher(&fake);
    let mut w = SearchWindow::new(s.sources(), Platform::default());

    w.send(Ev::QueryChanged("mkv".into()));
    settle(&mut w, &s);

    let view = w.view();
    assert!(view.warning.is_some());
    assert_eq!(view.sidebar.rows[0].health, SourceHealth::Unreachable);
    assert_eq!(view.sidebar.rows[0].kind, SourceKind::Server);
}

#[test]
fn a_cancelled_search_emits_nothing() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/m/a", 1)], 1),
    );
    let s = searcher(&fake);
    let id = server_source_id(URL, "media");
    s.cancel(4, &id);
    let mut events = Vec::new();
    s.run(4, &id, "a", Order::Ranked, None, &mut |e| events.push(e));
    assert!(events.is_empty());
}

#[test]
fn a_query_the_server_rejects_finishes_with_no_hits() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.reply(
        Method::Post,
        "/api/v1/search",
        Ok(Response {
            status: 400,
            body: json!({"error": "invalid_query"}),
            cookie: None,
            retry_after: None,
        }),
    );
    let s = searcher(&fake);
    let mut w = SearchWindow::new(s.sources(), Platform::default());
    w.send(Ev::QueryChanged("/(/".into()));
    settle(&mut w, &s);
    assert!(w.view().rows.is_empty());
    assert!(w.view().warning.is_none());
}

#[test]
fn token_files_are_read_only_for_file_storage() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretStore::new(dir.path().to_path_buf(), None);
    std::fs::create_dir_all(dir.path().join("tokens")).unwrap();
    std::fs::write(locate64_core::token_file_path(dir.path(), URL), "abc\n").unwrap();
    assert_eq!(store.token(URL, TokenStorage::File), Some("abc".into()));
    assert_eq!(store.token(URL, TokenStorage::Keychain), None);
    assert_eq!(store.token("http://other", TokenStorage::File), None);
}

fn run_events(fake: &FakeServer, generation: u64) -> Vec<Ev> {
    let s = searcher(fake);
    let mut events = Vec::new();
    s.run(
        generation,
        &server_source_id(URL, "media"),
        "q",
        Order::Ranked,
        None,
        &mut |e| events.push(e),
    );
    events
}

#[test]
fn a_second_page_failing_keeps_the_first_page_and_reports_failure() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/m/a", 1)], 2),
    );
    // no script for the second page: the Server stops answering
    let events = run_events(&fake, 1);
    assert!(matches!(
        events.as_slice(),
        [
            Ev::ServerPageReceived { offset: 0, .. },
            Ev::ServerSearchFailed { .. }
        ]
    ));
}

#[test]
fn a_malformed_hit_is_skipped_but_the_next_page_offset_still_counts_it() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    let mut bad = hit("/m/b", 1);
    bad["type"] = json!("socket");
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/m/a", 1), bad], 3),
    );
    fake.on(
        Method::Get,
        "/api/v1/search/r1?offset=2",
        page("r1", 2, vec![hit("/m/c", 1)], 3),
    );
    let events = run_events(&fake, 1);
    match &events[0] {
        Ev::ServerPageReceived {
            hits,
            offset: 0,
            total: 3,
            ..
        } => assert_eq!(hits.len(), 1),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        &events[1],
        Ev::ServerPageReceived { offset: 2, .. }
    ));
    assert!(matches!(&events[2], Ev::SearchTimed { .. }));
    assert!(matches!(&events[3], Ev::ServerSearchFinished { .. }));
}

#[test]
fn a_401_is_told_apart_from_an_unreachable_server() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.reply(Method::Post, "/api/v1/search", status(401));
    assert!(matches!(
        run_events(&fake, 1).as_slice(),
        [Ev::ServerSearchUnauthorized { generation: 1, .. }]
    ));
    // a later page too
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/a", 1)], 2),
    );
    fake.reply(Method::Get, "/api/v1/search/r1?offset=1", status(401));
    let events = run_events(&fake, 1);
    assert!(
        matches!(events.last(), Some(Ev::ServerSearchUnauthorized { .. })),
        "{events:?}"
    );
}

fn rate_limited(retry_after: Option<u64>) -> Result<Response, TransportError> {
    Ok(Response {
        status: 429,
        body: json!({"code": "rate_limited"}),
        cookie: None,
        retry_after,
    })
}

#[test]
fn a_429_carries_the_retry_after_for_both_codes() {
    for (code, wait, expected) in [
        ("rate_limited", Some(17), 17),
        ("too_many_searches", Some(1), 1),
        ("rate_limited", None, 1),
    ] {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.reply(
            Method::Post,
            "/api/v1/search",
            Ok(Response {
                status: 429,
                body: json!({"code": code}),
                cookie: None,
                retry_after: wait,
            }),
        );
        let events = run_events(&fake, 3);
        assert!(
            matches!(
                events.as_slice(),
                [Ev::ServerSearchRateLimited {
                    generation: 3,
                    retry_after_secs,
                    ..
                }] if *retry_after_secs == expected
            ),
            "{code}: {events:?}"
        );
    }
    // a later page
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/a", 1)], 2),
    );
    fake.reply(
        Method::Get,
        "/api/v1/search/r1?offset=1",
        rate_limited(Some(5)),
    );
    let events = run_events(&fake, 1);
    assert!(
        matches!(
            events.last(),
            Some(Ev::ServerSearchRateLimited {
                retry_after_secs: 5,
                ..
            })
        ),
        "{events:?}"
    );
}

/// A Server stored for the Guest, and a token store that would hand out a
/// token for that very URL (a stale one from an earlier sign-in).
fn guest_config() -> Config {
    Config::parse(&format!("[servers.'{URL}']\nusername = ''\nguest = true\n")).unwrap()
}

#[test]
fn a_guest_server_is_searched_with_no_token_and_its_sources_are_the_guests() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/a", 1), hit("/b", 2)], 3),
    );
    fake.on(
        Method::Get,
        "/api/v1/search/r1?offset=2",
        page("r1", 2, vec![hit("/c", 3)], 3),
    );
    let s = ServerSearcher::discover(&guest_config(), &Tokens, Box::new(fake.clone()));
    assert_eq!(
        s.sources(),
        [Source::server(server_source_id(URL, "media").as_str(), URL, "media").as_guest()]
    );
    let mut events = Vec::new();
    s.run(
        1,
        &server_source_id(URL, "media"),
        "q",
        Order::Ranked,
        None,
        &mut |e| events.push(e),
    );
    assert!(
        matches!(events.last(), Some(Ev::ServerSearchFinished { .. })),
        "{events:?}"
    );
    let seen = fake.seen();
    assert_eq!(seen.len(), 3, "{seen:?}");
    for request in seen {
        assert_eq!(request.token, "", "{request:?}");
    }
}

#[test]
fn a_guest_server_never_looks_up_a_token_and_asks_for_no_account_saved_searches() {
    struct NoTokens;
    impl TokenStore for NoTokens {
        fn token(&self, url: &str, _: TokenStorage) -> Option<String> {
            panic!("a guest Server has no token, but one was asked for {url}")
        }
    }
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    let s = ServerSearcher::discover(&guest_config(), &NoTokens, Box::new(fake.clone()));
    // the Guest's Server is watched for Updates (the event stream takes the
    // Guest) with no token to send
    assert_eq!(pairs(&s), [(URL.to_string(), String::new())]);
    assert_eq!(s.sources().len(), 1);
    // the Guest has no account: no account Saved searches are loaded or stored
    assert!(s.server_urls().is_empty());
    assert!(s.saved_searches(URL).is_err());
    let account = locate64_core::search_window::SavedSearch {
        name: "docs".into(),
        store: locate64_core::search_window::SavedSearchStore::Account { server: URL.into() },
        query: "q".into(),
        settings: locate64_core::search_window::ViewSettings::default(),
        id: None,
    };
    assert!(s.save_search(&account).is_err());
    // the preview and thumbnail endpoints send no bearer token either
    let source = server_source_id(URL, "media");
    let content = s.content(&source).unwrap();
    let _ = content.preview("/a");
    let _ = content.thumbnail("/a", 64);
    assert!(
        fake.seen().iter().all(|r| r.token.is_empty()),
        "{:?}",
        fake.seen()
    );
}

#[test]
fn a_guest_server_that_refuses_the_guest_adds_no_sources() {
    let fake = FakeServer::default();
    fake.reply(Method::Get, "/api/v1/databases", status(401));
    let s = ServerSearcher::discover(&guest_config(), &Tokens, Box::new(fake));
    assert!(s.sources().is_empty());
    assert!(s.connections().is_empty());
}

#[test]
fn cancelling_a_newer_generation_also_abandons_older_ones() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Post,
        "/api/v1/search",
        page("r1", 0, vec![hit("/m/a", 1)], 1),
    );
    let s = searcher(&fake);
    let id = server_source_id(URL, "media");
    s.cancel(5, &id);
    let mut events = Vec::new();
    s.run(3, &id, "q", Order::Ranked, None, &mut |e| events.push(e));
    s.run(6, &id, "q", Order::Ranked, None, &mut |e| events.push(e));
    assert_eq!(
        events.len(),
        3,
        "only generation 6 ran: page, time and finish"
    );
}

#[test]
fn source_ids_use_the_normalised_url() {
    assert_eq!(
        server_source_id("HTTP://Srv.Test/", "media"),
        server_source_id("http://srv.test", "media")
    );
}

#[test]
fn a_requests_debug_output_hides_its_credentials() {
    let r = Request::new(Method::Post, "http://h/x".into(), std::time::Duration::ZERO)
        .bearer("l64_secret")
        .cookie(Some("locate64_session=sess"))
        .json(json!({"password": "hunter2"}));
    let text = format!("{r:?}");
    for secret in ["l64_secret", "sess", "hunter2"] {
        assert!(!text.contains(secret), "{text}");
    }
    assert!(text.contains("http://h/x"));
}

#[test]
fn the_session_cookie_is_picked_by_name() {
    use locate64_gui::server::session_cookie;
    let cookies = [
        "other=1; Path=/",
        "locate64_session=abc; HttpOnly; Max-Age=5",
    ];
    assert_eq!(session_cookie(cookies), Some("locate64_session=abc".into()));
    assert_eq!(session_cookie(["other=1"]), None);
}

#[test]
fn a_column_order_goes_to_the_server_as_sort_and_direction() {
    for (order, sort, direction) in [
        (
            Order::By(SortKey::Size, Direction::Descending),
            "size",
            "desc",
        ),
        (
            Order::By(SortKey::Name, Direction::Ascending),
            "name",
            "asc",
        ),
        (
            Order::By(SortKey::Path, Direction::Ascending),
            "path",
            "asc",
        ),
        (
            Order::By(SortKey::Modified, Direction::Descending),
            "modified",
            "desc",
        ),
        (
            Order::By(SortKey::Created, Direction::Ascending),
            "created",
            "asc",
        ),
    ] {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.on(Method::Post, "/api/v1/search", page("r1", 0, vec![], 0));
        let s = searcher(&fake);
        s.run(
            1,
            &server_source_id(URL, "media"),
            "q",
            order,
            None,
            &mut |_| {},
        );
        assert_eq!(
            fake.seen()[1].body,
            Some(
                json!({"query": "q", "databases": ["media"], "sort": sort, "direction": direction})
            )
        );
    }
}

#[test]
fn a_search_names_the_searchers_time_zone_when_the_host_knows_it() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(Method::Post, "/api/v1/search", page("r1", 0, vec![], 0));
    let s = searcher(&fake);
    s.run(
        1,
        &server_source_id(URL, "media"),
        "modified:2023-11-15",
        Order::Ranked,
        Some("Asia/Tokyo"),
        &mut |_| {},
    );
    assert_eq!(
        fake.seen()[1].body,
        Some(json!({
            "query": "modified:2023-11-15", "databases": ["media"], "sort": "ranked",
            "time_zone": "Asia/Tokyo"
        }))
    );
}

mod streaming {
    use super::*;

    fn header() -> Value {
        json!({"type": "header", "mode": "stream", "sort": "ranked", "direction": "asc",
               "index_versions": {"media": 3}})
    }
    fn batch(hits: Vec<Value>) -> Value {
        json!({"type": "hits", "hits": hits})
    }
    fn trailer(total: u64, capped: bool, complete: bool) -> Value {
        json!({"type": "trailer", "total": total, "capped": capped, "complete": complete,
               "warnings": []})
    }
    fn fake_with(lines: Vec<Value>) -> FakeServer {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.stream("/api/v1/search", lines);
        fake
    }
    /// A short name for each event the stream parser emits.
    fn names(events: &[Ev]) -> Vec<String> {
        events
            .iter()
            .map(|e| match e {
                Ev::StreamStarted { .. } => "started".into(),
                Ev::StreamBatchReceived { hits, .. } => format!("batch {}", hits.len()),
                Ev::StreamTrailerReceived {
                    total,
                    capped,
                    complete,
                    ..
                } => format!("trailer {total} {capped} {complete}"),
                Ev::StreamCutOff { .. } => "cut-off".into(),
                Ev::SearchTimed { .. } => "timed".into(),
                Ev::ServerSearchFailed { .. } => "failed".into(),
                Ev::ServerPageReceived { .. } => "page".into(),
                Ev::ServerSearchFinished { .. } => "finished".into(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn header_batches_and_trailer_become_stream_events() {
        let fake = fake_with(vec![
            header(),
            batch(vec![hit("/m/a", 1), hit("/m/b", 2)]),
            batch(vec![hit("/m/c", 3)]),
            trailer(3, false, true),
        ]);
        assert_eq!(
            names(&run_events(&fake, 1)),
            [
                "started",
                "batch 2",
                "batch 1",
                "timed",
                "trailer 3 false true"
            ]
        );
    }

    #[test]
    fn a_capped_trailer_is_passed_on_as_incomplete() {
        let fake = fake_with(vec![
            header(),
            batch(vec![hit("/m/a", 1)]),
            trailer(1, true, false),
        ]);
        assert_eq!(
            names(&run_events(&fake, 1)).last().unwrap(),
            "trailer 1 true false"
        );
    }

    #[test]
    fn a_stream_without_a_trailer_is_cut_off_and_keeps_its_hits() {
        let fake = fake_with(vec![header(), batch(vec![hit("/m/a", 1)])]);
        assert_eq!(
            names(&run_events(&fake, 1)),
            ["started", "batch 1", "cut-off"]
        );
    }

    #[test]
    fn a_line_that_is_not_json_ends_the_stream_as_cut_off() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.streams.lock().unwrap().push((
            "/api/v1/search".into(),
            vec![header().to_string(), "{\"type\":\"hit".into()],
        ));
        assert_eq!(names(&run_events(&fake, 1)), ["started", "cut-off"]);
    }

    #[test]
    fn a_stream_that_never_sent_a_header_fails_the_search() {
        let fake = fake_with(vec![]);
        assert_eq!(names(&run_events(&fake, 1)), ["failed"]);
    }

    #[test]
    fn unknown_line_types_are_ignored() {
        let fake = fake_with(vec![
            header(),
            json!({"type": "progress", "scanned": 5}),
            trailer(0, false, true),
        ]);
        assert_eq!(
            names(&run_events(&fake, 1)),
            ["started", "timed", "trailer 0 false true"]
        );
    }

    #[test]
    fn cancelling_closes_the_stream_without_reading_further() {
        let fake = fake_with(vec![
            header(),
            batch(vec![hit("/m/a", 1)]),
            batch(vec![hit("/m/b", 1)]),
            trailer(2, false, true),
        ]);
        let s = searcher(&fake);
        let id = server_source_id(URL, "media");
        let mut events = Vec::new();
        s.run(1, &id, "q", Order::Ranked, None, &mut |e| {
            if matches!(e, Ev::StreamBatchReceived { .. }) {
                s.cancel(1, &id);
            }
            events.push(e);
        });
        assert_eq!(names(&events), ["started", "batch 1"]);
        assert_eq!(*fake.lines_read.lock().unwrap(), 2, "header and one batch");
    }

    struct CancelOnDrop<F: Fn()>(F);

    impl<F: Fn()> Drop for CancelOnDrop<F> {
        fn drop(&mut self) {
            (self.0)();
        }
    }

    #[test]
    fn cancelling_ends_a_stream_that_has_gone_silent_promptly() {
        use std::sync::atomic::Ordering;
        let fake = fake_with(vec![header(), batch(vec![hit("/m/a", 1)])]);
        fake.hang.store(true, Ordering::SeqCst);
        let s = searcher(&fake);
        let id = server_source_id(URL, "media");
        let started = std::time::Instant::now();
        let events = std::thread::scope(|scope| {
            let run = scope.spawn(|| {
                let mut events = Vec::new();
                s.run(1, &id, "q", Order::Ranked, None, &mut |e| events.push(e));
                events
            });
            // Cancels when dropped, so a failed wait does not leave the
            // scope joining a stream that stays silent for ever.
            let cancel = CancelOnDrop(|| s.cancel(1, &id));
            // Wait until the stream is open and silent.
            crate::support::until("the stream is open and silent", || {
                *fake.lines_read.lock().unwrap() >= 2
            });
            drop(cancel);
            run.join().unwrap()
        });
        assert!(
            started.elapsed().as_secs() < 5,
            "cancel waited for the silence to end"
        );
        assert!(fake.released_by_cancel.load(Ordering::SeqCst));
        assert_eq!(
            names(&events),
            ["started", "batch 1"],
            "nothing after cancel"
        );
    }

    #[test]
    fn the_search_asks_for_either_answer_shape() {
        let fake = fake_with(vec![header(), trailer(0, false, true)]);
        run_events(&fake, 1);
        let search = &fake.seen()[1];
        assert!(
            search
                .headers
                .iter()
                .any(|(n, v)| n == "Accept" && v == "application/json, application/x-ndjson")
        );
    }

    #[test]
    fn the_window_shows_streamed_hits_and_marks_a_cut_off_stream_incomplete() {
        let fake = fake_with(vec![
            header(),
            batch(vec![hit("/m/a.mkv", 1), hit("/m/b.mkv", 2)]),
        ]);
        let s = searcher(&fake);
        let mut w = SearchWindow::new(s.sources(), Platform::default());
        w.send(Ev::QueryChanged("mkv".into()));
        settle(&mut w, &s);
        let view = w.view();
        assert_eq!(view.rows.len(), 2);
        assert!(view.streaming.is_none());
        assert_eq!(
            view.status.as_ref().unwrap().id,
            "status-hit-count-incomplete"
        );
    }
}

mod http_stream {
    use super::*;
    use locate64_gui::server::HttpTransport;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    /// A Server that sends the head and a header line of a stream, then goes quiet.
    /// Its thread reports whether the client's close arrived as end-of-file, and how long that took.
    fn silent_stream_server() -> (String, std::thread::JoinHandle<(bool, Duration)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            // the whole head: what is left of it would count as an answer below
            let mut head = Vec::new();
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = conn.read(&mut buf).unwrap();
                assert!(n > 0, "closed within the head");
                head.extend_from_slice(&buf[..n]);
            }
            conn.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\n\
                  Transfer-Encoding: chunked\r\n\r\n",
            )
            .unwrap();
            let line = b"{\"type\":\"header\"}\n";
            write!(conn, "{:x}\r\n", line.len()).unwrap();
            conn.write_all(line).unwrap();
            conn.write_all(b"\r\n").unwrap();
            // Silent until the client closes the connection.
            conn.set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let waited = Instant::now();
            let eof = matches!(conn.read(&mut buf), Ok(0));
            (eof, waited.elapsed())
        });
        (url, handle)
    }

    #[test]
    fn cancelling_closes_a_real_connection_that_has_gone_silent() {
        let (url, server) = silent_stream_server();
        let transport = HttpTransport::new();
        let cancel = CancelSignal::default();
        let started = Instant::now();
        let mut lines = Vec::new();
        let reply = std::thread::scope(|scope| {
            let run = scope.spawn(|| {
                let request = Request::new(
                    Method::Post,
                    format!("{url}/api/v1/search"),
                    Duration::from_secs(60),
                );
                transport.send_streaming(&request, &cancel, &mut |l| {
                    lines.push(l.to_string());
                    // The header is in: cancel from outside while the Server is quiet.
                    let cancel = cancel.clone();
                    std::thread::spawn(move || cancel.cancel());
                    true
                })
            });
            run.join().unwrap()
        });
        assert_eq!(reply, Ok(StreamReply::Cancelled));
        assert_eq!(lines, [r#"{"type":"header"}"#]);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "waited for the silence"
        );
        let (eof, waited) = server.join().unwrap();
        assert!(eof, "the connection was not closed by the client");
        assert!(waited < Duration::from_secs(5), "closed after {waited:?}");
    }
}

mod saved_searches {
    use super::*;
    use locate64_core::search_window::{SavedSearch, SavedSearchStore, ViewSettings};

    fn account(name: &str, id: Option<i64>) -> SavedSearch {
        SavedSearch {
            name: name.into(),
            store: SavedSearchStore::Account { server: URL.into() },
            query: "ext:pdf".into(),
            settings: ViewSettings::default(),
            id,
        }
    }

    #[test]
    fn a_signed_in_server_is_listed_by_its_normal_url() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        assert_eq!(searcher(&fake).server_urls(), [URL]);
    }

    #[test]
    fn the_accounts_saved_searches_are_fetched_with_the_token() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.on(
            Method::Get,
            "/api/v1/saved-searches",
            json!([
                {"id": 1, "name": "docs", "query": "ext:pdf", "view_settings": {"view": "list"}},
                {"name": "broken"},
                {"id": 2, "query": "no name"}
            ]),
        );
        let (got, skipped) = searcher(&fake).saved_searches(URL).unwrap();
        assert_eq!(got.len(), 1, "entries without an id or a name are skipped");
        assert_eq!(skipped, 2);
        assert_eq!(got[0].id, Some(1));
        assert_eq!(
            got[0].store,
            SavedSearchStore::Account { server: URL.into() }
        );
        let sent = fake.seen().pop().unwrap();
        assert_eq!(sent.token, "tok123");
    }

    #[test]
    fn listing_fails_for_an_unreachable_or_unknown_server() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        let s = searcher(&fake);
        assert!(
            s.saved_searches(URL).is_err(),
            "nothing scripted: unreachable"
        );
        assert!(s.saved_searches("http://other.test").is_err());
    }

    #[test]
    fn a_new_saved_search_is_posted_and_the_servers_id_returned() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.reply(
            Method::Post,
            "/api/v1/saved-searches",
            Ok(Response {
                status: 201,
                body: json!({"id": 9, "name": "docs"}),
                cookie: None,
                retry_after: None,
            }),
        );
        let id = searcher(&fake).save_search(&account("docs", None)).unwrap();
        assert_eq!(id, Some(9));
        let sent = fake.seen().pop().unwrap();
        assert_eq!(sent.method, Method::Post);
        let body = sent.body.unwrap();
        assert_eq!(body["name"], "docs");
        assert_eq!(body["query"], "ext:pdf");
        assert!(body["view_settings"].is_object());
    }

    #[test]
    fn an_existing_saved_search_is_updated_with_put() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.on(Method::Put, "/api/v1/saved-searches/9", json!({"id": 9}));
        let id = searcher(&fake)
            .save_search(&account("docs", Some(9)))
            .unwrap();
        assert_eq!(id, Some(9));
        assert_eq!(fake.seen().pop().unwrap().method, Method::Put);
    }

    #[test]
    fn a_create_answered_without_an_id_fails() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.on(
            Method::Post,
            "/api/v1/saved-searches",
            json!({"name": "docs"}),
        );
        assert!(searcher(&fake).save_search(&account("docs", None)).is_err());
    }

    #[test]
    fn a_rejected_or_unreachable_save_fails() {
        let fake = FakeServer::default();
        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        fake.reply(
            Method::Post,
            "/api/v1/saved-searches",
            Ok(Response {
                status: 400,
                body: json!(null),
                cookie: None,
                retry_after: None,
            }),
        );
        let s = searcher(&fake);
        assert!(s.save_search(&account("docs", None)).is_err());
        assert!(s.save_search(&account("docs", Some(3))).is_err());
        let elsewhere = SavedSearch {
            store: SavedSearchStore::Account {
                server: "http://other.test".into(),
            },
            ..account("docs", None)
        };
        assert!(s.save_search(&elsewhere).is_err());
    }
}

#[test]
fn a_down_guest_server_keeps_no_synced_databases_even_if_the_config_names_some() {
    let config = Config::parse(&format!(
        "[servers.'{URL}']\nusername = ''\nguest = true\n[servers.'{URL}'.synced.media]\n"
    ))
    .unwrap();
    let s = ServerSearcher::discover(&config, &Tokens, Box::new(FakeServer::default()));
    assert!(s.sources().is_empty() && s.server_urls().is_empty());
}

// ---- Copy link (web-ui-polish/08) ----

fn server_link(server: &str, database: &str, path: &str) -> ServerHitLink {
    ServerHitLink {
        server: server.into(),
        link: HitLink::new(database, path),
    }
}

#[test]
fn hit_links_use_each_servers_public_url_else_the_address_it_is_reached_at() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.on(
        Method::Get,
        "/api/v1/version",
        json!({"version": "1.0", "public_url": "https://files.example/l64/"}),
    );
    fake.on(
        Method::Get,
        "http://plain.test/api/v1/version",
        json!({"version": "1.0", "public_url": null}),
    );
    // "http://old.test" does not answer: its address stands in.
    let s = searcher(&fake);
    let text = s.hit_links_text(&[
        server_link(URL, "media", "/a b.txt"),
        server_link("http://plain.test", "docs", "/x.txt"),
        server_link("http://old.test/", "m", "/y"),
        server_link(URL, "media", "/c"),
    ]);
    assert_eq!(
        text,
        "https://files.example/l64/open?db=media&path=%2Fa%20b.txt\n\
         http://plain.test/open?db=docs&path=%2Fx.txt\n\
         http://old.test/open?db=m&path=%2Fy\n\
         https://files.example/l64/open?db=media&path=%2Fc"
    );
    let asked = fake
        .seen()
        .iter()
        .filter(|r| r.url == format!("{URL}/api/v1/version"))
        .count();
    assert_eq!(asked, 1, "one version call per Server");
}

#[test]
fn a_copy_overtaken_by_a_newer_one_is_dropped() {
    let order = CopyOrder::default();
    let older = order.run(|| {
        // while the older copy still waits for its Servers, a newer one runs
        assert_eq!(order.run(|| "new"), Some("new"));
        "old"
    });
    assert_eq!(older, None);
    assert_eq!(order.run(|| "later"), Some("later"));
}

const OTHER: &str = "http://other.test";

fn two_servers() -> Config {
    Config::parse(&format!(
        "[servers.'{URL}']\nusername = 'ann'\ntoken_id = 7\ntoken_storage = 'file'\n\
         [servers.'{OTHER}']\nusername = 'ann'\ntoken_id = 8\ntoken_storage = 'file'\n"
    ))
    .unwrap()
}

fn live_fake() -> FakeServer {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", json!([{"name": "media"}]));
    fake.on(
        Method::Get,
        &format!("{OTHER}/api/v1/databases"),
        json!([{"name": "docs"}, {"name": "notes"}]),
    );
    fake.on(
        Method::Get,
        &format!("{OTHER}/api/v1/saved-searches"),
        json!([]),
    );
    fake
}

fn source_ids(s: &ServerSearcher) -> Vec<String> {
    let mut ids: Vec<String> = s
        .update_targets()
        .keys()
        .map(|id| id.as_str().to_string())
        .collect();
    ids.sort();
    ids
}

#[test]
fn a_server_signed_in_after_start_lists_and_searches_its_databases() {
    let fake = live_fake();
    let s = ServerSearcher::discover(&config(), &Tokens, Box::new(fake.clone()));
    assert_eq!(s.sources().len(), 1);
    let change = s.apply_config(&two_servers(), &Tokens);
    assert_eq!(s.sources().len(), 3);
    assert!(change.removed.is_empty());
    assert_eq!(change.listed.len(), 1);
    assert_eq!(change.listed[0].server, OTHER);
    assert_eq!(change.listed[0].databases.len(), 2);
    assert!(s.content(&server_source_id(OTHER, "docs")).is_some());
    assert_eq!(s.connections().len(), 2);
    assert!(
        s.saved_searches(OTHER).is_ok(),
        "its account Saved searches load"
    );
    assert_eq!(s.server_urls(), [OTHER, URL]);
    assert!(
        s.update_targets()
            .contains_key(&server_source_id(OTHER, "notes"))
    );
    // the Server that stayed was not asked again
    let asked = fake
        .seen()
        .iter()
        .filter(|r| r.url == format!("{URL}/api/v1/databases"))
        .count();
    assert_eq!(asked, 1);
}

#[test]
fn a_server_removed_after_start_takes_its_databases_along() {
    let fake = live_fake();
    let s = ServerSearcher::discover(&two_servers(), &Tokens, Box::new(fake));
    assert_eq!(s.sources().len(), 3);
    let change = s.apply_config(&config(), &Tokens);
    assert_eq!(change.removed, [OTHER]);
    assert!(change.listed.is_empty());
    assert_eq!(source_ids(&s), [server_source_id(URL, "media").as_str()]);
    assert!(s.content(&server_source_id(OTHER, "docs")).is_none());
    assert_eq!(s.connections().len(), 1);
    assert!(s.saved_searches(OTHER).is_err());
}

#[test]
fn a_server_down_at_start_lists_all_its_databases_once_it_answers() {
    let fake = FakeServer::default();
    let text = config_with_synced(URL, &["media"]);
    let s = discover_text(&text, &fake);
    assert!(s.is_unreachable(URL));
    assert_eq!(source_ids(&s).len(), 1);
    fake.on(
        Method::Get,
        "/api/v1/databases",
        json!([{"name": "media"}, {"name": "extra"}]),
    );
    let (_, listed) = s.refresh_databases(URL).unwrap();
    assert_eq!(listed.len(), 2);
    assert!(!s.is_unreachable(URL));
    assert!(unreachable_ids(&s).is_empty());
}

#[test]
fn a_server_signed_in_again_with_another_token_is_asked_again() {
    struct Rotating(Mutex<String>);
    impl TokenStore for Rotating {
        fn token(&self, _: &str, _: TokenStorage) -> Option<String> {
            Some(self.0.lock().unwrap().clone())
        }
    }
    let fake = live_fake();
    let tokens = Rotating(Mutex::new("old".into()));
    let s = ServerSearcher::discover(&config(), &tokens, Box::new(fake.clone()));
    *tokens.0.lock().unwrap() = "new".into();
    let change = s.apply_config(&config(), &tokens);
    assert_eq!(change.listed.len(), 1);
    assert_eq!(pairs(&s), [(URL.to_string(), "new".to_string())]);
}

#[test]
fn a_server_down_at_start_with_nothing_marked_lists_its_databases_once_it_answers() {
    let fake = FakeServer::default();
    let s = ServerSearcher::discover(&config(), &Tokens, Box::new(fake.clone()));
    assert!(s.sources().is_empty());
    // kept, so that it is asked again
    assert!(s.is_unreachable(URL));
    assert_eq!(s.connections().len(), 1);
    fake.on(Method::Get, "/api/v1/databases", json!([{"name": "media"}]));
    let (_, listed) = s.refresh_databases(URL).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(!s.is_unreachable(URL));
    assert_eq!(s.sources().len(), 1);
}

/// The window as `main.rs` starts it: the Sources, then what is unreachable.
fn window_at_start(s: &ServerSearcher) -> SearchWindow {
    let mut w = SearchWindow::new(s.sources(), Platform::default());
    for event in s.unreachable_events() {
        w.send(event);
    }
    w
}

/// The Servers the sidebar shows as unreachable, each with its Databases.
fn down_groups(w: &SearchWindow) -> Vec<(String, usize)> {
    let groups = w.view().sidebar.groups;
    groups
        .into_iter()
        .filter(|g| g.unreachable)
        .map(|g| (g.server.unwrap(), g.rows.len()))
        .collect()
}

#[test]
fn a_server_down_at_start_with_nothing_marked_is_shown_as_unreachable_until_it_answers() {
    for config in [config(), guest_config()] {
        let fake = FakeServer::default();
        let s = ServerSearcher::discover(&config, &Tokens, Box::new(fake.clone()));
        let mut w = window_at_start(&s);
        assert_eq!(down_groups(&w), [(URL.to_string(), 0)]);
        assert!(w.view().warning.is_some());

        fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
        let (guest, databases) = s.refresh_databases(URL).unwrap();
        w.send(Ev::ServerDatabasesChanged {
            server: URL.to_string(),
            guest,
            databases,
        });
        assert!(down_groups(&w).is_empty());
        assert_eq!(w.view().sidebar.groups[0].rows.len(), 1);
        assert_eq!(w.view().warning, None);
    }
}

#[test]
fn refreshing_while_the_config_is_applied_never_deadlocks() {
    let fake = live_fake();
    let s = Arc::new(ServerSearcher::discover(
        &two_servers(),
        &Tokens,
        Box::new(fake),
    ));
    let refresher = {
        let s = s.clone();
        std::thread::spawn(move || {
            for _ in 0..300 {
                s.refresh_databases(OTHER);
            }
        })
    };
    for i in 0..300 {
        let config = if i % 2 == 0 { config() } else { two_servers() };
        s.apply_config(&config, &Tokens);
    }
    refresher.join().unwrap();
}

/// The kept connections' URL and token.
fn pairs(s: &ServerSearcher) -> Vec<(String, String)> {
    s.connections()
        .into_iter()
        .map(|c| (c.url, c.token))
        .collect()
}

#[test]
fn an_account_answer_through_a_replaced_or_removed_connection_is_not_kept() {
    struct Rotating(Mutex<String>);
    impl TokenStore for Rotating {
        fn token(&self, _: &str, _: TokenStorage) -> Option<String> {
            Some(self.0.lock().unwrap().clone())
        }
    }
    let fake = live_fake();
    fake.on(Method::Get, "/api/v1/saved-searches", json!([]));
    let tokens = Rotating(Mutex::new("old".into()));
    let s = ServerSearcher::discover(&config(), &tokens, Box::new(fake.clone()));
    let (_, _, answered) = s.saved_searches_of(URL).unwrap();
    assert!(s.keeps_account(&answered));
    // signed in again: another connection, the old answer is of the old one
    *tokens.0.lock().unwrap() = "new".into();
    s.apply_config(&config(), &tokens);
    assert!(!s.keeps_account(&answered));
    let (_, _, fresh) = s.saved_searches_of(URL).unwrap();
    assert!(s.keeps_account(&fresh));
    // removed
    s.apply_config(&locate64_core::Config::parse("").unwrap(), &tokens);
    assert!(!s.keeps_account(&fresh));
}

#[test]
fn a_user_with_no_databases_on_the_server_still_has_an_account() {
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", json!([]));
    fake.on(Method::Get, "/api/v1/saved-searches", json!([]));
    let s = ServerSearcher::discover(&config(), &Tokens, Box::new(fake));
    assert!(s.sources().is_empty());
    let (_, _, id) = s.saved_searches_of(URL).unwrap();
    assert!(s.keeps_account(&id));
}

#[test]
fn the_connections_name_the_user_signed_in() {
    let s = ServerSearcher::discover(&config(), &Tokens, Box::new(live_fake()));
    let users: Vec<String> = s.connections().into_iter().map(|c| c.username).collect();
    assert_eq!(users, [config().servers()[0].username.clone()]);
}

#[test]
fn a_server_signed_in_again_as_another_user_with_the_same_token_is_connected_again() {
    let fake = live_fake();
    let s = ServerSearcher::discover(&config(), &Tokens, Box::new(fake));
    let other = Config::parse(&format!(
        "[servers.'{URL}']\nusername = 'bob'\ntoken_id = 7\ntoken_storage = 'file'\n"
    ))
    .unwrap();
    let change = s.apply_config(&other, &Tokens);
    assert_eq!(change.listed.len(), 1);
    let users: Vec<String> = s.connections().into_iter().map(|c| c.username).collect();
    assert_eq!(users, ["bob"]);
}

#[test]
fn marking_a_database_for_syncing_later_marks_its_source_and_says_so() {
    let fake = FakeServer::default();
    fake.on(
        Method::Get,
        "/api/v1/databases",
        databases(&["docs", "media"]),
    );
    let s = discover_text(&config_with_synced(URL, &["docs"]), &fake);
    let expect = |docs: bool, media: bool| -> Vec<Source> {
        [("docs", docs), ("media", media)]
            .map(|(name, on)| {
                let source = Source::server(server_source_id(URL, name).as_str(), URL, name);
                if on { source.marked_for_sync() } else { source }
            })
            .to_vec()
    };
    assert_eq!(s.sources(), expect(true, false));

    let change = s.apply_config(
        &Config::parse(&config_with_synced(URL, &["docs", "media"])).unwrap(),
        &Tokens,
    );
    assert_eq!(s.sources(), expect(true, true));
    assert!(change.listed.is_empty(), "the Server is the same one");
    assert_eq!(change.marked.len(), 1);
    assert_eq!(change.marked[0].server, URL);
    assert_eq!(
        change.marked[0]
            .databases
            .iter()
            .map(|d| d.marked_for_sync)
            .collect::<Vec<_>>(),
        [true, true]
    );

    // unmarked again, and nothing to say when nothing changed
    let change = s.apply_config(
        &Config::parse(&config_with_synced(URL, &["media"])).unwrap(),
        &Tokens,
    );
    assert_eq!(s.sources(), expect(false, true));
    assert_eq!(change.marked.len(), 1);
    let again = s.apply_config(
        &Config::parse(&config_with_synced(URL, &["media"])).unwrap(),
        &Tokens,
    );
    assert!(again.marked.is_empty());
}

#[test]
fn a_database_marked_while_the_server_was_down_is_listed_marked_when_it_is_back() {
    let fake = FakeServer::default();
    let s = discover_text(&config_with_synced(URL, &[]), &fake);
    assert!(s.sources().is_empty());

    s.apply_config(
        &Config::parse(&config_with_synced(URL, &["docs"])).unwrap(),
        &Tokens,
    );
    fake.on(
        Method::Get,
        "/api/v1/databases",
        databases(&["docs", "media"]),
    );
    let (_, listed) = s.refresh_databases(URL).expect("the Server answers now");
    assert_eq!(
        listed
            .iter()
            .map(|d| (d.display_name.as_str(), d.marked_for_sync))
            .collect::<Vec<_>>(),
        [("docs", true), ("media", false)]
    );
    assert_eq!(
        s.sources()[0],
        Source::server(server_source_id(URL, "docs").as_str(), URL, "docs").marked_for_sync()
    );
}
