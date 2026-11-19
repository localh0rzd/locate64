//! Runs the Server searches the search-window model asks for, against the
//! paged `/api/v1` search, and turns the answers into model events.
//!
//! HTTP sits behind [`Transport`] so the paging logic is testable without a
//! network.

use locate64_core::search_window::{SearchWindowEvent, Source, SourceId};
use locate64_core::{Config, Hit, TokenStorage, WireHit, normalise_server_url, token_file_path};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// An HTTP method the client uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// One authenticated request to a Server.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: Method,
    /// The Server's base URL joined with the path, e.g. `http://h/api/v1/search`.
    pub url: String,
    /// The API token, sent as a bearer token.
    pub token: String,
    pub body: Option<Value>,
    /// Gives up on the whole request after this long.
    pub timeout: Duration,
}

/// Time allowed to list a Server's Databases at startup.
pub const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);
/// Time allowed for one page of a search.
pub const SEARCH_TIMEOUT: Duration = Duration::from_secs(60);

/// A Server's answer: the status code and the JSON body (`Null` if none).
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}

/// Sends requests; `Err` means the Server could not be reached.
pub trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> Result<Response, String>;
}

/// Plain-HTTP transport over `reqwest`.
pub struct HttpTransport {
    client: reqwest::blocking::Client,
}

impl HttpTransport {
    pub fn new() -> HttpTransport {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(DISCOVERY_TIMEOUT)
            .build()
            .expect("HTTP client builds");
        HttpTransport { client }
    }
}

impl Default for HttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport for HttpTransport {
    fn send(&self, request: &Request) -> Result<Response, String> {
        let builder = match request.method {
            Method::Get => self.client.get(&request.url),
            Method::Post => self.client.post(&request.url),
        }
        .timeout(request.timeout)
        .bearer_auth(&request.token);
        let builder = match &request.body {
            Some(body) => builder.json(body),
            None => builder,
        };
        let response = builder.send().map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let body = response.json().unwrap_or(Value::Null);
        Ok(Response { status, body })
    }
}

/// Where API tokens are kept.
pub trait TokenStore {
    /// The API token stored for the Server at `url`.
    fn token(&self, url: &str, storage: TokenStorage) -> Option<String>;
}

/// Reads the `0600` token files of [`token_file_path`]. The OS keychain
/// backends are not implemented yet: such tokens are not found.
// TODO(settings-window/16): keychain backends and the writer of these files.
pub struct FileTokenStore {
    config_dir: PathBuf,
}

impl FileTokenStore {
    /// Token files live under `config_dir`, the directory of the loaded config file.
    pub fn new(config_dir: PathBuf) -> FileTokenStore {
        FileTokenStore { config_dir }
    }
}

impl TokenStore for FileTokenStore {
    fn token(&self, url: &str, storage: TokenStorage) -> Option<String> {
        if storage != TokenStorage::File {
            return None;
        }
        let text = std::fs::read_to_string(token_file_path(&self.config_dir, url)).ok()?;
        let token = text.trim();
        (!token.is_empty()).then(|| token.to_string())
    }
}

struct Conn {
    url: String,
    token: String,
}

struct ServerSource {
    id: SourceId,
    conn: usize,
    database: String,
}

/// Searches the Databases of the configured Servers.
pub struct ServerSearcher {
    transport: Box<dyn Transport>,
    conns: Vec<Conn>,
    sources: Vec<ServerSource>,
    /// The highest cancelled search counter per Source: counters only grow,
    /// so that and every older search is abandoned.
    cancelled: Mutex<HashMap<SourceId, u64>>,
}

impl ServerSearcher {
    /// Connects to every signed-in Server in `config` whose token is found and
    /// lists the Databases its User can see; each becomes a Source. A Server
    /// that cannot be reached or listed contributes no Sources.
    pub fn discover(
        config: &Config,
        tokens: &dyn TokenStore,
        transport: Box<dyn Transport>,
    ) -> ServerSearcher {
        let mut conns = Vec::new();
        let mut sources = Vec::new();
        for def in config.servers() {
            let Some(token) = def
                .token_id
                .and_then(|_| tokens.token(&def.url, def.token_storage))
            else {
                continue;
            };
            let request = Request {
                method: Method::Get,
                url: endpoint(&def.url, "/api/v1/databases"),
                token: token.clone(),
                body: None,
                timeout: DISCOVERY_TIMEOUT,
            };
            let Ok(Response { status: 200, body }) = transport.send(&request) else {
                continue;
            };
            let conn = conns.len();
            conns.push(Conn {
                url: def.url.clone(),
                token,
            });
            for db in body.as_array().into_iter().flatten() {
                if let Some(name) = db["name"].as_str() {
                    sources.push(ServerSource {
                        id: server_source_id(&def.url, name),
                        conn,
                        database: name.to_string(),
                    });
                }
            }
        }
        ServerSearcher {
            transport,
            conns,
            sources,
            cancelled: Mutex::new(HashMap::new()),
        }
    }

    /// The model's Server Sources, grouped by Server in config order.
    pub fn sources(&self) -> Vec<Source> {
        self.sources
            .iter()
            .map(|s| {
                Source::server(
                    s.id.as_str(),
                    normal_url(&self.conns[s.conn].url),
                    s.database.as_str(),
                )
            })
            .collect()
    }

    /// Records that the model abandoned the search `generation` of `source`.
    pub fn cancel(&self, generation: u64, source: &SourceId) {
        let mut cancelled = self.cancelled.lock().unwrap();
        let highest = cancelled.entry(source.clone()).or_insert(generation);
        *highest = (*highest).max(generation);
    }

    fn is_cancelled(&self, generation: u64, source: &SourceId) -> bool {
        self.cancelled
            .lock()
            .unwrap()
            .get(source)
            .is_some_and(|&highest| generation <= highest)
    }

    /// Runs one Server search to the end, handing each event to `emit`: a
    /// `ServerPageReceived` per page, then `ServerSearchFinished`, or
    /// `ServerSearchFailed` if the Server stops answering. A cancelled search
    /// emits nothing more. A Query the Server rejects yields no Hits, as a
    /// local Query that does not parse does.
    pub fn run(
        &self,
        generation: u64,
        source: &SourceId,
        query: &str,
        emit: &mut dyn FnMut(SearchWindowEvent),
    ) {
        let Some(s) = self.sources.iter().find(|s| &s.id == source) else {
            return;
        };
        let conn = &self.conns[s.conn];
        let page_event = |offset: u64, hits: Vec<Hit>, total: u64, capped: bool| {
            SearchWindowEvent::ServerPageReceived {
                generation,
                source: source.clone(),
                offset,
                hits,
                total,
                capped,
            }
        };
        let fail = |emit: &mut dyn FnMut(SearchWindowEvent)| {
            if !self.is_cancelled(generation, source) {
                emit(SearchWindowEvent::ServerSearchFailed {
                    generation,
                    source: source.clone(),
                });
            }
        };
        let mut request = Request {
            method: Method::Post,
            url: endpoint(&conn.url, "/api/v1/search"),
            token: conn.token.clone(),
            body: Some(json!({"query": query, "databases": [s.database]})),
            timeout: SEARCH_TIMEOUT,
        };
        let mut next_offset = 0u64;
        loop {
            let reply = self.transport.send(&request);
            if self.is_cancelled(generation, source) {
                return;
            }
            let body = match reply {
                Ok(Response { status: 200, body }) => body,
                Ok(Response { status: 400, .. }) if next_offset == 0 => {
                    emit(page_event(0, Vec::new(), 0, false));
                    emit(SearchWindowEvent::ServerSearchFinished {
                        generation,
                        source: source.clone(),
                    });
                    return;
                }
                // TODO: a 401 (revoked token) is not told apart from an unreachable Server yet.
                _ => return fail(emit),
            };
            let hits: Vec<Hit> = body["hits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|h| serde_json::from_value::<WireHit>(h.clone()).ok())
                .map(Hit::from)
                .collect();
            let total = body["total"].as_u64().unwrap_or(0);
            let capped = body["capped"].as_bool().unwrap_or(false);
            let count = body["hits"].as_array().map_or(0, Vec::len) as u64;
            emit(page_event(next_offset, hits, total, capped));
            next_offset += count;
            let result_id = body["result_id"].as_str();
            let Some(id) = result_id.filter(|_| count > 0 && next_offset < total) else {
                emit(SearchWindowEvent::ServerSearchFinished {
                    generation,
                    source: source.clone(),
                });
                return;
            };
            request = Request {
                method: Method::Get,
                url: format!(
                    "{}?offset={next_offset}",
                    endpoint(&conn.url, &format!("/api/v1/search/{id}"))
                ),
                token: conn.token.clone(),
                body: None,
                timeout: SEARCH_TIMEOUT,
            };
        }
    }
}

fn endpoint(base: &str, path: &str) -> String {
    format!("{}{path}", base.trim_end_matches('/'))
}

/// A Server's URL in its normal form, the form used in Source ids.
fn normal_url(url: &str) -> String {
    normalise_server_url(url).unwrap_or_else(|| url.trim_end_matches('/').to_string())
}

/// The id of a Server's Database as a Source: unique across Servers and
/// local Databases.
pub fn server_source_id(server_url: &str, database: &str) -> SourceId {
    SourceId::new(format!("{database}@{}", normal_url(server_url)))
}
