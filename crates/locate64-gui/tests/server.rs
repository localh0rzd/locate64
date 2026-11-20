//! Server search through the host glue, against a scripted fake Server.

use locate64_core::search_window::{
    Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, SourceHealth,
    SourceKind,
};
use locate64_core::{Config, Direction, Order, SortKey, TokenStorage};
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::{
    Method, Request, Response, ServerSearcher, TokenStore, Transport, server_source_id,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const URL: &str = "http://srv.test";

type Script = Vec<(Method, String, Result<Response, String>)>;

/// Answers each request from a script of (method, path-and-query, response) and
/// records every request it sees.
#[derive(Clone, Default)]
struct FakeServer {
    script: Arc<Mutex<Script>>,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl FakeServer {
    fn on(&self, method: Method, path: &str, body: Value) -> &Self {
        self.reply(
            method,
            path,
            Ok(Response {
                status: 200,
                body,
                cookie: None,
            }),
        )
    }
    fn reply(&self, method: Method, path: &str, r: Result<Response, String>) -> &Self {
        self.script.lock().unwrap().push((method, path.into(), r));
        self
    }
    fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl Transport for FakeServer {
    fn send(&self, request: &Request) -> Result<Response, String> {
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
            Cmd::ScheduleServerPause { generation, .. } => {
                events.push(Ev::ServerPauseElapsed { generation })
            }
            Cmd::StartServerSearch {
                generation,
                source,
                query,
                order,
            } => s.run(generation, &source, &query, order, &mut |e| events.push(e)),
            Cmd::CancelServerSearch { generation, source } => s.cancel(generation, &source),
            // This host has no local Sources; selection actions are not exercised.
            Cmd::RunLocalSearch { .. }
            | Cmd::CheckPathsExist { .. }
            | Cmd::Open { .. }
            | Cmd::OpenFolder { .. }
            | Cmd::OpenWith { .. }
            | Cmd::CopyToClipboard { .. }
            | Cmd::Download { .. }
            | Cmd::CopyLink { .. }
            | Cmd::AppendHistory { .. }
            | Cmd::ScheduleHistoryPause { .. }
            | Cmd::SaveSearch { .. }
            | Cmd::LoadViewSettings { .. }
            | Cmd::PersistViewSettings { .. }
            // TODO(search-window/16): web-only commands, never sent to the native GUI.
            | Cmd::LookUpExportSize { .. }
            | Cmd::SyncSource { .. }
            | Cmd::CancelSync { .. }
            | Cmd::DiscardSyncedIndex { .. }
            | Cmd::SetLanguage { .. }
            | Cmd::UserMenuAction { .. } => {}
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
        locate64_core::search_window::Source::server(
            server_source_id(URL, "media").as_str(),
            URL,
            "media"
        )
    );
    assert_eq!(fake.seen()[0].timeout, std::time::Duration::from_secs(5));
    assert_eq!(fake.seen()[0].token, "tok123");
}

#[test]
fn an_unreachable_server_adds_no_sources() {
    let fake = FakeServer::default();
    assert!(searcher(&fake).sources().is_empty());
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
    s.run(4, &id, "a", Order::Ranked, &mut |e| events.push(e));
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
fn a_rejected_token_currently_reads_as_an_unreachable_server() {
    // TODO in server.rs: auth errors are not distinguished from unreachable yet.
    let fake = FakeServer::default();
    fake.on(Method::Get, "/api/v1/databases", databases(&["media"]));
    fake.reply(
        Method::Post,
        "/api/v1/search",
        Ok(Response {
            status: 401,
            body: Value::Null,
            cookie: None,
        }),
    );
    assert!(matches!(
        run_events(&fake, 1).as_slice(),
        [Ev::ServerSearchFailed { .. }]
    ));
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
    s.run(3, &id, "q", Order::Ranked, &mut |e| events.push(e));
    s.run(6, &id, "q", Order::Ranked, &mut |e| events.push(e));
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
        s.run(1, &server_source_id(URL, "media"), "q", order, &mut |_| {});
        assert_eq!(
            fake.seen()[1].body,
            Some(
                json!({"query": "q", "databases": ["media"], "sort": sort, "direction": direction})
            )
        );
    }
}
