//! Runs the Server searches the search-window model asks for, against the
//! paged `/api/v1` search, and turns the answers into model events.
//!
//! HTTP sits behind [`Transport`] so the paging logic is testable without a
//! network.

use locate64_core::search_window::{SearchWindowEvent, Source, SourceId};
use locate64_core::{Config, Hit, Order, TokenStorage, WireHit, normalise_server_url};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

/// An HTTP method the client uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Delete,
}

/// One authenticated request to a Server.
#[derive(Clone, PartialEq)]
pub struct Request {
    pub method: Method,
    /// The Server's base URL joined with the path, e.g. `http://h/api/v1/search`.
    pub url: String,
    /// The API token, sent as a bearer token; empty sends none.
    pub token: String,
    pub body: Option<Value>,
    /// A session cookie (`name=value`) to send, for the sign-in flow.
    pub cookie: Option<String>,
    /// Extra headers, such as `X-Locate64-Csrf`.
    pub headers: Vec<(String, String)>,
    /// Gives up on the whole request after this long.
    pub timeout: Duration,
}

impl Request {
    /// A request without credentials or body.
    pub fn new(method: Method, url: String, timeout: Duration) -> Request {
        Request {
            method,
            url,
            token: String::new(),
            body: None,
            cookie: None,
            headers: Vec::new(),
            timeout,
        }
    }

    /// Authenticates with an API token.
    pub fn bearer(mut self, token: &str) -> Request {
        self.token = token.to_string();
        self
    }

    /// Sends a JSON body.
    pub fn json(mut self, body: Value) -> Request {
        self.body = Some(body);
        self
    }

    /// Sends a session cookie (`name=value`).
    pub fn cookie(mut self, cookie: Option<&str>) -> Request {
        self.cookie = cookie.map(str::to_string);
        self
    }

    /// Adds a header.
    pub fn header(mut self, name: &str, value: &str) -> Request {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

/// Shows the request without its token, cookie or body.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("token", &(!self.token.is_empty()).then_some("***"))
            .field("cookie", &self.cookie.as_ref().map(|_| "***"))
            .field("body", &self.body.as_ref().map(|_| "***"))
            .field(
                "headers",
                &self.headers.iter().map(|(n, _)| n).collect::<Vec<_>>(),
            )
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// The `name=value` of the Server's session cookie among `Set-Cookie` values.
pub fn session_cookie<'a>(set_cookies: impl IntoIterator<Item = &'a str>) -> Option<String> {
    set_cookies
        .into_iter()
        .filter_map(|v| v.split(';').next())
        .find(|pair| pair.starts_with("locate64_session="))
        .map(str::to_string)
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
    /// The `name=value` part of a `Set-Cookie` the Server sent.
    pub cookie: Option<String>,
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
            Method::Delete => self.client.delete(&request.url),
        }
        .timeout(request.timeout);
        let mut builder = if request.token.is_empty() {
            builder
        } else {
            builder.bearer_auth(&request.token)
        };
        if let Some(cookie) = &request.cookie {
            builder = builder.header(reqwest::header::COOKIE, cookie);
        }
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        let builder = match &request.body {
            Some(body) => builder.json(body),
            None => builder,
        };
        let response = builder.send().map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let cookie = session_cookie(
            response
                .headers()
                .get_all(reqwest::header::SET_COOKIE)
                .iter()
                .filter_map(|v| v.to_str().ok()),
        );
        let body = response.json().unwrap_or(Value::Null);
        Ok(Response {
            status,
            body,
            cookie,
        })
    }
}

/// Where API tokens are kept.
pub trait TokenStore {
    /// The API token stored for the Server at `url`.
    fn token(&self, url: &str, storage: TokenStorage) -> Option<String>;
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
            let request = Request::new(
                Method::Get,
                endpoint(&def.url, "/api/v1/databases"),
                DISCOVERY_TIMEOUT,
            )
            .bearer(&token);
            let Ok(Response {
                status: 200, body, ..
            }) = transport.send(&request)
            else {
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
        order: Order,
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
        let started = std::time::Instant::now();
        let finish = |emit: &mut dyn FnMut(SearchWindowEvent)| {
            emit(SearchWindowEvent::SearchTimed {
                generation,
                source: source.clone(),
                elapsed_ms: started.elapsed().as_millis() as u64,
            });
            emit(SearchWindowEvent::ServerSearchFinished {
                generation,
                source: source.clone(),
            });
        };
        let fail = |emit: &mut dyn FnMut(SearchWindowEvent)| {
            if !self.is_cancelled(generation, source) {
                emit(SearchWindowEvent::ServerSearchFailed {
                    generation,
                    source: source.clone(),
                });
            }
        };
        let mut request = Request::new(
            Method::Post,
            endpoint(&conn.url, "/api/v1/search"),
            SEARCH_TIMEOUT,
        )
        .bearer(&conn.token)
        .json(search_body(query, &s.database, order));
        let mut next_offset = 0u64;
        loop {
            let reply = self.transport.send(&request);
            if self.is_cancelled(generation, source) {
                return;
            }
            let body = match reply {
                Ok(Response {
                    status: 200, body, ..
                }) => body,
                Ok(Response { status: 400, .. }) if next_offset == 0 => {
                    emit(page_event(0, Vec::new(), 0, false));
                    finish(emit);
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
                finish(emit);
                return;
            };
            request = Request::new(
                Method::Get,
                format!(
                    "{}?offset={next_offset}",
                    endpoint(&conn.url, &format!("/api/v1/search/{id}"))
                ),
                SEARCH_TIMEOUT,
            )
            .bearer(&conn.token);
        }
    }
}

pub fn endpoint(base: &str, path: &str) -> String {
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

/// The body of `POST /api/v1/search`: `sort` is `ranked` or a column name, and
/// `direction` (`asc` or `desc`) accompanies a column.
fn search_body(query: &str, database: &str, order: Order) -> Value {
    let mut body = json!({"query": query, "databases": [database]});
    match order {
        Order::Ranked => body["sort"] = json!("ranked"),
        Order::By(key, direction) => {
            body["sort"] = json!(key.wire_name());
            body["direction"] = json!(direction.wire_name());
        }
    }
    body
}
