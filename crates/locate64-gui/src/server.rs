//! Runs the Server searches the search-window model asks for, against the
//! paged `/api/v1` search, and turns the answers into model events.
//!
//! HTTP sits behind [`Transport`] so the paging logic is testable without a
//! network.

use locate64_client::{ClientError, Tls, Trust};
use locate64_core::search_window::{
    ListedDatabase, SavedSearch, SavedSearchStore, SearchWindowEvent, ServerHitLink, Source,
    SourceHealth, SourceId, saved_search_from_json, saved_search_to_json,
};
use locate64_core::{
    Config, Fingerprint, Hit, Order, TokenStorage, WireHit, normal_url, server_source_id,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

/// An HTTP method the client uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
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
    /// The most bytes `send_bytes` reads from the answer.
    pub max_body: u64,
    /// Trust exactly the certificate with this fingerprint (https only); without
    /// one the Server's origin pin of the transport, else the system roots.
    pub pin: Option<Fingerprint>,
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
            max_body: MAX_BYTES_BODY,
            pin: None,
        }
    }

    /// Limits how many bytes `send_bytes` reads from the answer.
    pub fn max_body(mut self, bytes: u64) -> Request {
        self.max_body = bytes;
        self
    }

    /// Trusts exactly this certificate (see [`Request::pin`]).
    pub fn pinned(mut self, pin: Fingerprint) -> Request {
        self.pin = Some(pin);
        self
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

/// The transport's error for an answer over the request's size limit: the
/// Server did answer.
pub const ANSWER_TOO_LARGE: &str = "the Server's answer is too large";

/// Time allowed to list a Server's Databases at startup.
pub const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);
/// Time allowed for one Saved search request.
pub const SAVED_SEARCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Time allowed for one preview or thumbnail request.
pub const CONTENT_TIMEOUT: Duration = Duration::from_secs(30);
/// Most bytes `send_bytes` reads from one answer.
const MAX_BYTES_BODY: u64 = 8 << 20;
/// Time allowed for one page of a search.
pub const SEARCH_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a stream may stay silent before it counts as cut off (as the
/// CLI's `IDLE_TIMEOUT`). A stream that keeps sending runs as long as it likes.
pub const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// The `Accept` of a search: a slow one answers with an NDJSON stream.
pub const SEARCH_ACCEPT: &str = "application/json, application/x-ndjson";

/// A Server's answer: the status code and the JSON body (`Null` if none).
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Value,
    /// The `name=value` part of a `Set-Cookie` the Server sent.
    pub cookie: Option<String>,
    /// The `Retry-After` of the answer, in whole seconds, if it has one.
    pub retry_after: Option<u64>,
}

/// A Server's answer to a request for bytes (a thumbnail): the status code
/// and the body as sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BytesResponse {
    pub status: u16,
    /// The `ETag` header, if the answer has one.
    pub etag: Option<String>,
    /// The `Retry-After` of the answer, in whole seconds, if it has one.
    pub retry_after: Option<u64>,
    pub body: Vec<u8>,
}

/// Tells a running request to close. Cloning shares the signal.
#[derive(Clone, Default)]
pub struct CancelSignal(Arc<CancelState>);

#[derive(Default)]
struct CancelState {
    cancelled: Mutex<bool>,
    woken: Condvar,
    /// Wakes the async waiter; a permit is kept, so a cancel before the wait is not lost.
    notify: tokio::sync::Notify,
}

impl CancelSignal {
    /// Cancels: every current and later wait ends.
    pub fn cancel(&self) {
        *self.0.cancelled.lock().unwrap() = true;
        self.0.woken.notify_all();
        self.0.notify.notify_one();
    }

    /// Whether `other` is a clone of this very signal.
    pub fn is_same(&self, other: &CancelSignal) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.cancelled.lock().unwrap()
    }

    /// Blocks until cancelled or `timeout` passes; whether it was cancelled.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let guard = self.0.cancelled.lock().unwrap();
        *self
            .0
            .woken
            .wait_timeout_while(guard, timeout, |cancelled| !*cancelled)
            .unwrap()
            .0
    }

    /// Completes when cancelled.
    pub async fn cancelled(&self) {
        while !self.is_cancelled() {
            self.0.notify.notified().await;
        }
    }
}

/// How a request that may be answered with an NDJSON stream was answered.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamReply {
    /// An ordinary JSON answer.
    Json(Response),
    /// An NDJSON stream: every line was handed to the line callback, and the
    /// body has ended (cleanly, or because the connection broke or the
    /// callback stopped reading).
    Lines,
    /// The request was cancelled and closed; nothing more is to be read.
    Cancelled,
}

/// Why a request got no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// The Server could not be reached, or its answer was unusable.
    Failed(String),
    /// The Server's certificate is not trusted and nothing is pinned for it.
    Untrusted { fingerprint: Fingerprint },
    /// The answer is over the request's size limit: the Server did answer.
    TooLarge,
    /// The Server presented another certificate than the pinned one.
    Changed {
        pinned: Fingerprint,
        presented: Fingerprint,
    },
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransportError::Failed(message) => f.write_str(message),
            TransportError::TooLarge => f.write_str(ANSWER_TOO_LARGE),
            TransportError::Untrusted { fingerprint } => write!(
                f,
                "the Server's certificate is not trusted (SHA-256 fingerprint {fingerprint})"
            ),
            TransportError::Changed { pinned, presented } => write!(
                f,
                "the Server's certificate is not the pinned one: pinned {pinned}, presented {presented}"
            ),
        }
    }
}

impl std::error::Error for TransportError {}

impl From<String> for TransportError {
    fn from(message: String) -> Self {
        TransportError::Failed(message)
    }
}

impl From<&str> for TransportError {
    fn from(message: &str) -> Self {
        TransportError::Failed(message.to_string())
    }
}

impl From<TransportError> for String {
    fn from(e: TransportError) -> String {
        e.to_string()
    }
}

impl From<ClientError> for TransportError {
    fn from(e: ClientError) -> Self {
        match e {
            ClientError::Failed(message) => TransportError::Failed(message),
            ClientError::Untrusted { fingerprint, .. } => TransportError::Untrusted { fingerprint },
            ClientError::Changed { pinned, presented } => {
                TransportError::Changed { pinned, presented }
            }
        }
    }
}

/// Sends requests; `Err` means there was no answer: the Server could not be
/// reached, or its certificate was refused.
pub trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> Result<Response, TransportError>;

    /// Sends `request` and returns the body as bytes, whatever it holds.
    /// Without support a transport reports the Server as unreachable.
    fn send_bytes(&self, request: &Request) -> Result<BytesResponse, TransportError> {
        let _ = request;
        Err("this transport cannot fetch bytes".into())
    }

    /// Sends `request`, whose answer may be an NDJSON stream (`Content-Type:
    /// application/x-ndjson`). Each line of a stream goes to `on_line` as it
    /// arrives; returning `false` stops reading and closes the connection,
    /// which cancels the Server's evaluation. Without NDJSON support a
    /// transport answers every request as JSON.
    ///
    /// `cancel` aborts the request wherever it is, also while the Server is
    /// silent: the connection is closed, which cancels the Server's evaluation.
    fn send_streaming(
        &self,
        request: &Request,
        cancel: &CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<StreamReply, TransportError> {
        let _ = (cancel, on_line);
        self.send(request).map(StreamReply::Json)
    }
}

/// A shared transport: the searcher, the sync services and the update
/// watchers use one, so a pin set once reaches all of them.
impl<T: Transport + ?Sized> Transport for Arc<T> {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        (**self).send(request)
    }

    fn send_bytes(&self, request: &Request) -> Result<BytesResponse, TransportError> {
        (**self).send_bytes(request)
    }

    fn send_streaming(
        &self,
        request: &Request,
        cancel: &CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<StreamReply, TransportError> {
        (**self).send_streaming(request, cancel, on_line)
    }
}

/// HTTP and HTTPS transport over `reqwest`: blocking for ordinary requests,
/// async (on a runtime of its own per call) for streams, so that they can be
/// aborted.
///
/// TLS trust is decided by `locate64-client`'s verifier, the one the CLI uses:
/// a certificate is accepted when it chains to the bundled web PKI roots or,
/// for a Server with a pin (`Request::pin`, or the pin of its origin from
/// [`HttpTransport::with_pins`]), when it is exactly the pinned one. A refused
/// certificate is reported as [`TransportError::Untrusted`] / `Changed`.
pub struct HttpTransport {
    /// The pin of each Server's origin (`https://host:port`), for requests
    /// that carry none of their own.
    pins: RwLock<HashMap<String, Fingerprint>>,
    /// One pair of clients per trust (no pin, or one pin).
    clients: Mutex<HashMap<Option<Fingerprint>, Arc<Clients>>>,
}

struct Clients {
    /// Built on first use by a blocking call: never inside an async context.
    client: std::sync::OnceLock<reqwest::blocking::Client>,
    streaming: reqwest::Client,
    tls: Tls,
}

impl HttpTransport {
    pub fn new() -> HttpTransport {
        HttpTransport {
            pins: RwLock::new(HashMap::new()),
            clients: Mutex::new(HashMap::new()),
        }
    }

    /// A transport that trusts the pinned certificates of the Servers of `config`.
    pub fn for_config(config: &Config) -> HttpTransport {
        HttpTransport::new().with_pins(
            config
                .servers()
                .iter()
                .filter_map(|s| Some((s.url.clone(), s.tls_fingerprint.clone()?))),
        )
    }

    /// Pins the Servers at these URLs: their requests that carry no pin of
    /// their own are sent trusting exactly that certificate.
    pub fn with_pins(self, pins: impl IntoIterator<Item = (String, Fingerprint)>) -> HttpTransport {
        self.set_pins(pins);
        self
    }

    /// The pins are exactly these from the next request on (a Server signed
    /// in to, removed, or pinned to another certificate).
    pub fn set_pins(&self, pins: impl IntoIterator<Item = (String, Fingerprint)>) {
        let pins: HashMap<String, Fingerprint> = pins
            .into_iter()
            .filter_map(|(url, pin)| Some((origin_of(&url)?, pin)))
            .collect();
        *self.pins.write().unwrap() = pins;
    }

    /// The pin to trust for `request`: its own, else its origin's.
    fn pin_for(&self, request: &Request) -> Option<Fingerprint> {
        request.pin.clone().or_else(|| {
            self.pins
                .read()
                .unwrap()
                .get(&origin_of(&request.url)?)
                .cloned()
        })
    }

    fn clients_for(&self, request: &Request) -> Result<Arc<Clients>, TransportError> {
        let pin = self.pin_for(request);
        let mut clients = self.clients.lock().unwrap();
        if let Some(found) = clients.get(&pin) {
            return Ok(found.clone());
        }
        // Both clients below take the same preconfigured rustls config: a rustls
        // version split between reqwest and locate64-client would make them
        // build as "unknown backend" and fail the TLS tests (settings_tls).
        let tls = Tls::for_trust(match &pin {
            Some(pin) => Trust::Pinned(pin.clone()),
            None => Trust::System,
        })?;
        // Every stream runs on a runtime of its own that ends with it: no idle
        // connection may outlive that runtime's dispatch task.
        let streaming = reqwest::Client::builder()
            .tls_backend_preconfigured(tls.client_config())
            .connect_timeout(DISCOVERY_TIMEOUT)
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| e.to_string())?;
        let made = Arc::new(Clients {
            client: std::sync::OnceLock::new(),
            streaming,
            tls,
        });
        clients.insert(pin, made.clone());
        Ok(made)
    }
}

/// `scheme://host:port` of `url`, which is what a pin belongs to.
fn origin_of(url: &str) -> Option<String> {
    let origin = reqwest::Url::parse(url).ok()?.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

impl Clients {
    fn blocking(&self) -> Result<&reqwest::blocking::Client, TransportError> {
        if let Some(client) = self.client.get() {
            return Ok(client);
        }
        let client = reqwest::blocking::Client::builder()
            .tls_backend_preconfigured(self.tls.client_config())
            .connect_timeout(DISCOVERY_TIMEOUT)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(self.client.get_or_init(|| client))
    }

    /// What a failed request means: a refused certificate is told apart from
    /// a connection that simply broke.
    fn explain(&self, e: reqwest::Error) -> TransportError {
        TransportError::from(self.tls.explain(&e))
    }
}

impl Default for HttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

fn http_method(method: Method) -> reqwest::Method {
    match method {
        Method::Get => reqwest::Method::GET,
        Method::Post => reqwest::Method::POST,
        Method::Put => reqwest::Method::PUT,
        Method::Patch => reqwest::Method::PATCH,
        Method::Delete => reqwest::Method::DELETE,
    }
}

/// The headers of `request`: bearer token, session cookie and the extras.
fn request_headers(request: &Request) -> Result<reqwest::header::HeaderMap, String> {
    use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderName, HeaderValue};
    let invalid = |e: &dyn std::fmt::Display| format!("invalid request header: {e}");
    let mut headers = HeaderMap::new();
    if !request.token.is_empty() {
        let mut value =
            HeaderValue::from_str(&format!("Bearer {}", request.token)).map_err(|e| invalid(&e))?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
    }
    if let Some(cookie) = &request.cookie {
        let mut value = HeaderValue::from_str(cookie).map_err(|e| invalid(&e))?;
        value.set_sensitive(true);
        headers.insert(COOKIE, value);
    }
    for (name, value) in &request.headers {
        headers.insert(
            HeaderName::from_bytes(name.as_bytes()).map_err(|e| invalid(&e))?,
            HeaderValue::from_str(value).map_err(|e| invalid(&e))?,
        );
    }
    Ok(headers)
}

/// The status code, session cookie and `Retry-After` seconds of a response head.
fn response_meta(
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
) -> (u16, Option<String>, Option<u64>) {
    let cookie = session_cookie(
        headers
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok()),
    );
    let retry_after = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    (status.as_u16(), cookie, retry_after)
}

fn is_line_stream(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.starts_with("application/x-ndjson") || v.starts_with("text/event-stream")
        })
}

impl Transport for HttpTransport {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        let clients = self.clients_for(request)?;
        let mut builder = clients
            .blocking()?
            .request(http_method(request.method), &request.url)
            .headers(request_headers(request)?)
            .timeout(request.timeout);
        if let Some(body) = &request.body {
            builder = builder.json(body);
        }
        let response = builder.send().map_err(|e| clients.explain(e))?;
        let (status, cookie, retry_after) = response_meta(response.status(), response.headers());
        let body = response.json().unwrap_or(Value::Null);
        Ok(Response {
            status,
            body,
            cookie,
            retry_after,
        })
    }

    fn send_bytes(&self, request: &Request) -> Result<BytesResponse, TransportError> {
        let clients = self.clients_for(request)?;
        let response = clients
            .blocking()?
            .request(http_method(request.method), &request.url)
            .headers(request_headers(request)?)
            .timeout(request.timeout)
            .send()
            .map_err(|e| clients.explain(e))?;
        let (status, _, retry_after) = response_meta(response.status(), response.headers());
        let etag = response
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        // a thumbnail is a few tens of KiB; refuse a body over the request's
        // limit rather than cut it short
        let limit = request.max_body;
        if response.content_length().is_some_and(|n| n > limit) {
            return Err(TransportError::TooLarge);
        }
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(response, limit + 1), &mut body)
            .map_err(|e| e.to_string())?;
        if body.len() as u64 > limit {
            return Err(TransportError::TooLarge);
        }
        Ok(BytesResponse {
            status,
            etag,
            retry_after,
            body,
        })
    }

    fn send_streaming(
        &self,
        request: &Request,
        cancel: &CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<StreamReply, TransportError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let reply = runtime.block_on(self.stream(request, cancel, on_line));
        // Do not wait for a task still inside a blocking DNS lookup.
        runtime.shutdown_background();
        reply
    }
}

impl HttpTransport {
    async fn stream(
        &self,
        request: &Request,
        cancel: &CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<StreamReply, TransportError> {
        let clients = self.clients_for(request)?;
        let mut builder = clients
            .streaming
            .request(http_method(request.method), &request.url)
            .headers(request_headers(request)?);
        if let Some(body) = &request.body {
            builder = builder.json(body);
        }
        // The time to the response head is limited by the request's timeout;
        // the body is limited by idle time only.
        let mut response = tokio::select! {
            () = cancel.cancelled() => return Ok(StreamReply::Cancelled),
            head = tokio::time::timeout(request.timeout, builder.send()) => head
                .map_err(|_| "the Server did not answer in time".to_string())?
                .map_err(|e| clients.explain(e))?,
        };
        if !is_line_stream(response.headers()) {
            let (status, cookie, retry_after) =
                response_meta(response.status(), response.headers());
            let body = tokio::select! {
                () = cancel.cancelled() => return Ok(StreamReply::Cancelled),
                body = tokio::time::timeout(request.timeout, response.json::<Value>()) => {
                    body.ok().and_then(Result::ok).unwrap_or(Value::Null)
                }
            };
            return Ok(StreamReply::Json(Response {
                status,
                body,
                cookie,
                retry_after,
            }));
        }
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let chunk = tokio::select! {
                () = cancel.cancelled() => return Ok(StreamReply::Cancelled),
                chunk = tokio::time::timeout(STREAM_IDLE_TIMEOUT, response.chunk()) => chunk,
            };
            // Silence, a read error and the end of the body all end the
            // stream; the caller notices a missing trailer.
            let Ok(Ok(Some(chunk))) = chunk else { break };
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                if !line.trim().is_empty() && !on_line(line.trim_end()) {
                    return Ok(StreamReply::Lines);
                }
            }
        }
        Ok(StreamReply::Lines)
    }
}

/// Where API tokens are kept.
pub trait TokenStore {
    /// The API token stored for the Server at `url`.
    fn token(&self, url: &str, storage: TokenStorage) -> Option<String>;
}

/// One kept connection: the Server, the token it is reached with and the User.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptConnection {
    pub url: String,
    pub token: String,
    pub username: String,
}

/// Which connection answered: a new sign-in is another one.
#[derive(Clone)]
pub struct ConnId(Arc<Conn>);

impl std::fmt::Debug for ConnId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ConnId({})", self.0.url)
    }
}

struct Conn {
    url: String,
    /// The User signed in (the config's `username`).
    username: String,
    /// The API token; `None` for a guest Server (no token, no account).
    token: Option<String>,
    /// The Server did not answer (or failed with a 5xx) when it was
    /// discovered: only its Synced Databases are known, until a read of its
    /// Databases succeeds.
    unreachable: AtomicBool,
}

impl Conn {
    fn is_unreachable(&self) -> bool {
        self.unreachable.load(Ordering::SeqCst)
    }

    fn is_guest(&self) -> bool {
        self.token.is_none()
    }

    /// The token to send; empty (no `Authorization` header) for the Guest.
    fn bearer(&self) -> &str {
        self.token.as_deref().unwrap_or("")
    }
}

#[derive(Clone)]
struct ServerSource {
    id: SourceId,
    conn: Arc<Conn>,
    database: String,
    /// Marked for syncing in the config, and the Server is not the Guest's.
    synced: bool,
}

/// The preview and thumbnail endpoints of one Database on a Server
/// (content-access/01, 02): what the Preview pane asks for a Hit that has the
/// `content` Permission.
pub struct ServerContent<'a> {
    transport: &'a dyn Transport,
    url: String,
    token: String,
    database: String,
}

impl<'a> ServerContent<'a> {
    pub fn new(transport: &'a dyn Transport, url: &str, token: &str, database: &str) -> Self {
        ServerContent {
            transport,
            url: url.to_string(),
            token: token.to_string(),
            database: database.to_string(),
        }
    }

    fn url_for(&self, endpoint_name: &str, params: &[(&str, &str)]) -> Result<String, String> {
        let base = endpoint(
            &self.url,
            &format!("/api/v1/databases/{}/{endpoint_name}", self.database),
        );
        reqwest::Url::parse_with_params(&base, params)
            .map(String::from)
            .map_err(|e| e.to_string())
    }

    /// The Server's preview descriptor of the Entry at Published path `path`.
    pub fn preview(&self, path: &str) -> PreviewAnswer {
        let url = match self.url_for("preview", &[("path", path)]) {
            Ok(url) => url,
            Err(_) => return PreviewAnswer::Unreachable,
        };
        let request = Request::new(Method::Get, url, CONTENT_TIMEOUT).bearer(&self.token);
        match self.transport.send(&request) {
            Err(_) => PreviewAnswer::Unreachable,
            Ok(response) => {
                let code = response.body["code"].as_str();
                match (response.status, code) {
                    (200, _) => PreviewAnswer::Descriptor(response.body),
                    (403, Some("no_content_permission")) => PreviewAnswer::Refused,
                    (404, Some("file_missing")) => PreviewAnswer::FileMissing,
                    (status, _) => PreviewAnswer::Failed(Failure {
                        status,
                        retry_after: response.retry_after,
                    }),
                }
            }
        }
    }

    /// The Server's thumbnail of `path` for size bucket `size`.
    pub fn thumbnail(&self, path: &str, size: u32) -> ThumbnailAnswer {
        let size = size.to_string();
        let url = match self.url_for("thumbnail", &[("path", path), ("size", &size)]) {
            Ok(url) => url,
            Err(_) => return ThumbnailAnswer::Unreachable,
        };
        let request = Request::new(Method::Get, url, CONTENT_TIMEOUT).bearer(&self.token);
        match self.transport.send_bytes(&request) {
            // the Server served it, too big to take: no local read either
            Err(TransportError::TooLarge) => ThumbnailAnswer::GrantedNothing,
            Err(_) => ThumbnailAnswer::Unreachable,
            Ok(response) => match response.status {
                200 if !response.body.is_empty() => ThumbnailAnswer::Image(response.body),
                200 | 204 => ThumbnailAnswer::GrantedNothing,
                403 => ThumbnailAnswer::Refused,
                status => ThumbnailAnswer::Failed(Failure {
                    status,
                    retry_after: response.retry_after,
                }),
            },
        }
    }
}

/// An answer of a content endpoint that says nothing about the `content`
/// grant (401, 404, 429, 5xx ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub status: u16,
    /// The `Retry-After` of the answer, in whole seconds, if it has one.
    pub retry_after: Option<u64>,
}

/// What a Server's preview endpoint said (content-access/15).
#[derive(Clone, Debug, PartialEq)]
pub enum PreviewAnswer {
    /// 200: the descriptor.
    Descriptor(Value),
    /// 403 `no_content_permission`.
    Refused,
    /// 404 `file_missing`.
    FileMissing,
    Failed(Failure),
    /// No answer at all.
    Unreachable,
}

/// What a Server's thumbnail endpoint said (content-access/15).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThumbnailAnswer {
    Image(Vec<u8>),
    /// The `content` Permission is granted but there is no thumbnail (204).
    GrantedNothing,
    /// No `content` Permission (403).
    Refused,
    /// Any other status: no verdict on the grant.
    Failed(Failure),
    /// No answer at all.
    Unreachable,
}

/// What `ServerSearcher::apply_config` changed.
#[derive(Debug, Default)]
pub struct ServersChange {
    /// The normal URLs of the Servers that are kept no more.
    pub removed: Vec<String>,
    /// The Servers asked again (new, or signed in with another token), with
    /// their Databases.
    pub listed: Vec<ListedServer>,
    /// The kept Servers whose Databases' marks for syncing changed in the
    /// config, with their Databases; the window offers or withdraws "Sync now".
    pub marked: Vec<ListedServer>,
    /// Which Sources of those, or Servers without Sources, are unreachable.
    pub unreachable: Vec<SearchWindowEvent>,
}

/// One Server's Databases, as listed.
#[derive(Debug)]
pub struct ListedServer {
    /// The Server's normal URL.
    pub server: String,
    /// The connection is the Guest's.
    pub guest: bool,
    pub databases: Vec<ListedDatabase>,
}

/// The token to send for `def`: `Some(None)` for a guest Server, `None` when
/// a signed-in Server's token is not found.
fn token_of(def: &locate64_core::ServerDef, tokens: &dyn TokenStore) -> Option<Option<String>> {
    // A guest Server has no token, and none is looked up: one left over from
    // an earlier sign-in is not the Guest's.
    if def.guest {
        return Some(None);
    }
    def.token_id
        .and_then(|_| tokens.token(&def.url, def.token_storage))
        .map(Some)
}

/// Asks the Server of `def` which Databases its User sees. `None` for a
/// Server that is not kept: no token or a refusal.
fn connect(
    def: &locate64_core::ServerDef,
    tokens: &dyn TokenStore,
    transport: &dyn Transport,
) -> Option<(Arc<Conn>, Vec<ServerSource>)> {
    let token = token_of(def, tokens)?;
    let request = Request::new(
        Method::Get,
        endpoint(&def.url, "/api/v1/databases"),
        DISCOVERY_TIMEOUT,
    )
    .bearer(token.as_deref().unwrap_or(""));
    let listed = match transport.send(&request) {
        // a 200 that is no list (a captive portal) is no answer
        Ok(Response {
            status: 200, body, ..
        }) if body.is_array() => Some(body),
        Ok(Response { status, .. }) if status < 500 && status != 200 => return None,
        // No answer, a 5xx or a broken body: the Server is down for now.
        _ => None,
    };
    let unreachable = listed.is_none();
    // a guest Server has no account, so no Synced indexes either
    let synced: &[_] = if def.guest { &[] } else { &def.synced };
    // down with nothing marked: kept with no Sources, so it is asked again
    // (`refresh_databases`) and lists its Databases once it answers
    let conn = Arc::new(Conn {
        url: def.url.clone(),
        username: def.username.clone(),
        token,
        unreachable: AtomicBool::new(unreachable),
    });
    let names = match &listed {
        None => synced.iter().map(|d| d.database.as_str()).collect(),
        Some(body) => body
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|db| db["name"].as_str())
            .collect::<Vec<_>>(),
    };
    let sources = names
        .into_iter()
        .map(|name| ServerSource {
            id: server_source_id(&def.url, name),
            conn: conn.clone(),
            database: name.to_string(),
            synced: synced.iter().any(|d| d.database == name),
        })
        .collect();
    Some((conn, sources))
}

/// Tells the model that a Server that did not answer is unreachable: its
/// `sources`, or the Server itself when it has none.
fn unreachable_events_of(conn: &Conn, sources: &[ServerSource]) -> Vec<SearchWindowEvent> {
    if !conn.is_unreachable() {
        return Vec::new();
    }
    if sources.is_empty() {
        return vec![SearchWindowEvent::ServerUnreachable {
            server: normal_url(&conn.url),
            guest: conn.is_guest(),
        }];
    }
    sources
        .iter()
        .map(|s| SearchWindowEvent::SourceHealthChanged {
            source: s.id.clone(),
            health: SourceHealth::Unreachable,
        })
        .collect()
}

/// The Databases `config` marks for syncing, per Server (none for a guest one).
fn marks_of(config: &Config) -> HashMap<String, HashSet<String>> {
    config
        .servers()
        .iter()
        .map(|def| {
            let marked = if def.guest {
                HashSet::new()
            } else {
                def.synced.iter().map(|d| d.database.clone()).collect()
            };
            (normal_url(&def.url), marked)
        })
        .collect()
}

/// Searches the Databases of the configured Servers.
pub struct ServerSearcher {
    transport: Box<dyn Transport>,
    /// The kept Servers in config order; changes with the config
    /// ([`ServerSearcher::apply_config`]).
    conns: RwLock<Vec<Arc<Conn>>>,
    /// One `apply_config` at a time.
    applying: Mutex<()>,
    /// Changes when the Server says its Databases changed.
    sources: RwLock<Vec<ServerSource>>,
    /// The Databases the config marks for syncing, per Server (by `normal_url`;
    /// empty for the Guest's): known also for a Server that is down and has no
    /// Source for them yet.
    marks: RwLock<HashMap<String, HashSet<String>>>,
    /// The highest cancelled search counter per Source: counters only grow,
    /// so that and every older search is abandoned.
    cancelled: Mutex<HashMap<SourceId, u64>>,
    /// The requests running now, by Source and search counter.
    running: Mutex<HashMap<SourceId, Vec<(u64, CancelSignal)>>>,
}

/// One Server search as `ServerSearcher::run` registered it.
#[derive(Clone, Copy)]
struct RegisteredSearch<'a> {
    generation: u64,
    source: &'a SourceId,
    query: &'a str,
    order: Order,
    time_zone: Option<&'a str>,
}

impl ServerSearcher {
    /// Connects to every signed-in Server in `config` whose token is found and
    /// lists the Databases its User can see; each becomes a Source. A Server
    /// that does not answer (or answers 5xx) is kept as unreachable, with
    /// the Databases marked for syncing as its Sources: their Synced indexes
    /// can be searched. A Server that answers with a refusal (401, 403)
    /// contributes nothing.
    pub fn discover(
        config: &Config,
        tokens: &dyn TokenStore,
        transport: Box<dyn Transport>,
    ) -> ServerSearcher {
        let mut conns = Vec::new();
        let mut sources = Vec::new();
        for def in config.servers() {
            if let Some((conn, found)) = connect(def, tokens, transport.as_ref()) {
                conns.push(conn);
                sources.extend(found);
            }
        }
        ServerSearcher {
            transport,
            conns: RwLock::new(conns),
            applying: Mutex::new(()),
            sources: RwLock::new(sources),
            marks: RwLock::new(marks_of(config)),
            cancelled: Mutex::new(HashMap::new()),
            running: Mutex::new(HashMap::new()),
        }
    }

    /// The Servers of `config` are the ones kept now (a Server signed in to or
    /// removed, a new token): a Server already kept with the same token stays
    /// as it is, a new or re-signed-in one is asked for its Databases (this
    /// blocks for the answer), a gone one is dropped with its Sources.
    pub fn apply_config(&self, config: &Config, tokens: &dyn TokenStore) -> ServersChange {
        let _one_at_a_time = self.applying.lock().unwrap();
        let before: Vec<Arc<Conn>> = self.conns.read().unwrap().clone();
        let mut conns: Vec<Arc<Conn>> = Vec::new();
        let mut found: Vec<ServerSource> = Vec::new();
        let mut listed = Vec::new();
        let mut unreachable = Vec::new();
        for def in config.servers() {
            let wanted = normal_url(&def.url);
            let kept = before.iter().find(|c| normal_url(&c.url) == wanted);
            if let Some(kept) = kept
                && let Some(token) = token_of(def, tokens)
                && token == kept.token
                // another User with the same token is another account
                && def.username == kept.username
            {
                conns.push(kept.clone());
                continue;
            }
            let Some((conn, sources)) = connect(def, tokens, self.transport.as_ref()) else {
                continue;
            };
            unreachable.extend(unreachable_events_of(&conn, &sources));
            listed.push(ListedServer {
                server: wanted,
                guest: conn.is_guest(),
                databases: sources
                    .iter()
                    .map(|s| ListedDatabase {
                        id: s.id.clone(),
                        display_name: s.database.clone(),
                        marked_for_sync: s.synced,
                    })
                    .collect(),
            });
            found.extend(sources);
            conns.push(conn);
        }
        let removed: Vec<String> = before
            .iter()
            .map(|c| normal_url(&c.url))
            .filter(|url| !conns.iter().any(|c| normal_url(&c.url) == *url))
            .collect();
        // swap both lists together: readers take `conns` first, then `sources`
        let mut conns_now = self.conns.write().unwrap();
        let mut sources = self.sources.write().unwrap();
        let mut ordered = Vec::new();
        for conn in &conns {
            let fresh: Vec<ServerSource> = found
                .iter()
                .filter(|s| Arc::ptr_eq(&s.conn, conn))
                .cloned()
                .collect();
            if fresh.is_empty() {
                ordered.extend(
                    sources
                        .iter()
                        .filter(|s| Arc::ptr_eq(&s.conn, conn))
                        .cloned(),
                );
            } else {
                ordered.extend(fresh);
            }
        }
        *sources = ordered;
        // a kept Server follows the config's marks (a Server just asked has them)
        let mut marked = Vec::new();
        for def in config.servers() {
            let Some(conn) = conns
                .iter()
                .find(|c| normal_url(&c.url) == normal_url(&def.url))
            else {
                continue;
            };
            let wanted: &[_] = if def.guest { &[] } else { &def.synced };
            let mut changed = false;
            let mut databases = Vec::new();
            for s in sources.iter_mut().filter(|s| Arc::ptr_eq(&s.conn, conn)) {
                let now = wanted.iter().any(|d| d.database == s.database);
                changed |= now != s.synced;
                s.synced = now;
                databases.push(ListedDatabase {
                    id: s.id.clone(),
                    display_name: s.database.clone(),
                    marked_for_sync: now,
                });
            }
            let asked_now = listed.iter().any(|l| l.server == normal_url(&def.url));
            if changed && !asked_now {
                marked.push(ListedServer {
                    server: normal_url(&def.url),
                    guest: conn.is_guest(),
                    databases,
                });
            }
        }
        *self.marks.write().unwrap() = marks_of(config);
        *conns_now = conns;
        ServersChange {
            removed,
            listed,
            marked,
            unreachable,
        }
    }

    /// Reads the Databases the User of the signed-in (or guest) Server at
    /// `server` sees now, and makes them its Sources: a new one can be
    /// searched, a removed one cannot. Also whether the connection is the Guest's. `None` when the Server is
    /// not kept or does not give a list; the Sources stay as they were then.
    pub fn refresh_databases(&self, server: &str) -> Option<(bool, Vec<ListedDatabase>)> {
        let wanted = normal_url(server);
        let conn = self
            .conns
            .read()
            .unwrap()
            .iter()
            .find(|c| normal_url(&c.url) == wanted)?
            .clone();
        let request = Request::new(
            Method::Get,
            endpoint(&conn.url, "/api/v1/databases"),
            DISCOVERY_TIMEOUT,
        )
        .bearer(conn.bearer());
        let response = self.transport.send(&request).ok()?;
        if response.status != 200 || !response.body.is_array() {
            return None;
        }
        let names: Vec<String> = response
            .body
            .as_array()?
            .iter()
            .filter_map(|db| db["name"].as_str().map(str::to_string))
            .collect();
        // `conns` before `sources`, as `apply_config` takes them
        let conns = self.conns.read().unwrap();
        // a Server that was removed while this asked is not listed again
        if !conns.iter().any(|c| Arc::ptr_eq(c, &conn)) {
            return None;
        }
        let mut sources = self.sources.write().unwrap();
        let synced: HashSet<String> = self
            .marks
            .read()
            .unwrap()
            .get(&normal_url(&conn.url))
            .cloned()
            .unwrap_or_default();
        let at = sources
            .iter()
            .position(|s| Arc::ptr_eq(&s.conn, &conn))
            .unwrap_or(sources.len());
        sources.retain(|s| !Arc::ptr_eq(&s.conn, &conn));
        let mut fresh = Vec::new();
        let mut listed = Vec::new();
        for name in names {
            let id = server_source_id(&conn.url, &name);
            listed.push(ListedDatabase {
                id: id.clone(),
                display_name: name.clone(),
                marked_for_sync: synced.contains(&name),
            });
            fresh.push(ServerSource {
                id,
                conn: conn.clone(),
                synced: synced.contains(&name),
                database: name,
            });
        }
        sources.splice(at..at, fresh);
        // it answered: no longer only its Synced Databases are known
        conn.unreachable.store(false, Ordering::SeqCst);
        Some((conn.is_guest(), listed))
    }

    /// Whether the Server at `url` (any spelling) did not answer at discovery.
    pub fn is_unreachable(&self, url: &str) -> bool {
        let wanted = normal_url(url);
        self.conns
            .read()
            .unwrap()
            .iter()
            .any(|c| c.is_unreachable() && normal_url(&c.url) == wanted)
    }

    /// Tells the model which Sources, and which Servers without Sources, are
    /// unreachable, before any search.
    pub fn unreachable_events(&self) -> Vec<SearchWindowEvent> {
        // `conns` before `sources`, as `apply_config` takes them
        let conns = self.conns.read().unwrap();
        let sources = self.sources.read().unwrap();
        conns
            .iter()
            .flat_map(|conn| {
                let own: Vec<ServerSource> = sources
                    .iter()
                    .filter(|s| Arc::ptr_eq(&s.conn, conn))
                    .cloned()
                    .collect();
                unreachable_events_of(conn, &own)
            })
            .collect()
    }

    /// The model's Server Sources, grouped by Server in config order.
    pub fn sources(&self) -> Vec<Source> {
        self.sources
            .read()
            .unwrap()
            .iter()
            .map(|s| {
                let conn = &s.conn;
                let source =
                    Source::server(s.id.as_str(), normal_url(&conn.url), s.database.as_str());
                let source = if s.synced {
                    source.marked_for_sync()
                } else {
                    source
                };
                if conn.is_guest() {
                    source.as_guest()
                } else {
                    source
                }
            })
            .collect()
    }

    /// The content endpoints of the Database behind `source`; `None` for a
    /// Source that is not one of a signed-in Server's.
    pub fn content(&self, source: &SourceId) -> Option<ServerContent<'_>> {
        let sources = self.sources.read().unwrap();
        let s = sources.iter().find(|s| &s.id == source)?;
        let conn = &s.conn;
        Some(ServerContent::new(
            self.transport.as_ref(),
            &conn.url,
            conn.bearer(),
            &s.database,
        ))
    }

    /// Every kept Server with the token to send (empty for a guest Server: no
    /// `Authorization` header), for the Update watchers. The event stream
    /// takes the Guest too; Export sync leaves guest Servers out itself.
    pub fn connections(&self) -> Vec<KeptConnection> {
        self.conns
            .read()
            .unwrap()
            .iter()
            .map(|c| KeptConnection {
                url: c.url.clone(),
                token: c.bearer().to_string(),
                username: c.username.clone(),
            })
            .collect()
    }

    /// Whether `id` is still a kept, signed-in (not Guest) connection: an
    /// answer got through it is of the account that is signed in now.
    pub fn keeps_account(&self, id: &ConnId) -> bool {
        !id.0.is_guest()
            && self
                .conns
                .read()
                .unwrap()
                .iter()
                .any(|c| Arc::ptr_eq(c, &id.0))
    }

    /// Each Server Source's Server (normal URL) and Database name.
    pub fn update_targets(&self) -> HashMap<SourceId, (String, String)> {
        self.sources
            .read()
            .unwrap()
            .iter()
            .map(|s| (s.id.clone(), (normal_url(&s.conn.url), s.database.clone())))
            .collect()
    }

    /// The normal URLs of the signed-in Servers kept at startup, unreachable
    /// ones with Synced Databases included. A guest Server has no account and
    /// is not among them.
    pub fn server_urls(&self) -> Vec<String> {
        self.conns
            .read()
            .unwrap()
            .iter()
            .filter(|c| !c.is_guest())
            .map(|c| normal_url(&c.url))
            .collect()
    }

    /// The signed-in Server at `server`; a guest Server has no account and is
    /// not one.
    fn conn_for(&self, server: &str) -> Result<Arc<Conn>, String> {
        let wanted = normal_url(server);
        self.conns
            .read()
            .unwrap()
            .iter()
            .find(|c| !c.is_guest() && normal_url(&c.url) == wanted)
            .cloned()
            .ok_or_else(|| format!("not signed in to {server}"))
    }

    /// The Saved searches of the User's account on `server`, and how many
    /// entries were skipped for lacking an id or a name.
    pub fn saved_searches(&self, server: &str) -> Result<(Vec<SavedSearch>, u64), String> {
        self.saved_searches_of(server)
            .map(|(found, skipped, _)| (found, skipped))
    }

    /// `saved_searches`, with the connection that answered.
    pub fn saved_searches_of(
        &self,
        server: &str,
    ) -> Result<(Vec<SavedSearch>, u64, ConnId), String> {
        let conn = self.conn_for(server)?;
        let request = Request::new(
            Method::Get,
            endpoint(&conn.url, "/api/v1/saved-searches"),
            SAVED_SEARCH_TIMEOUT,
        )
        .bearer(conn.bearer());
        let response = self.transport.send(&request)?;
        if response.status != 200 {
            return Err(format!("the Server answered {}", response.status));
        }
        let store = normal_url(&conn.url);
        let items = response.body.as_array().map_or(&[][..], Vec::as_slice);
        let found: Vec<SavedSearch> = items
            .iter()
            .filter_map(|v| {
                let id = v["id"].as_i64()?;
                saved_search_from_json(
                    SavedSearchStore::Account {
                        server: store.clone(),
                    },
                    v,
                    Some(id),
                )
            })
            .collect();
        let skipped = (items.len() - found.len()) as u64;
        Ok((found, skipped, ConnId(conn)))
    }

    /// Stores an account Saved search: created (`POST`) when it has no id,
    /// otherwise updated (`PUT`). Returns the Server's id.
    pub fn save_search(&self, search: &SavedSearch) -> Result<Option<i64>, String> {
        let SavedSearchStore::Account { server } = &search.store else {
            return Err("not an account Saved search".into());
        };
        let conn = self.conn_for(server)?;
        let (method, path) = match search.id {
            None => (Method::Post, "/api/v1/saved-searches".to_string()),
            Some(id) => (Method::Put, format!("/api/v1/saved-searches/{id}")),
        };
        let request = Request::new(method, endpoint(&conn.url, &path), SAVED_SEARCH_TIMEOUT)
            .bearer(conn.bearer())
            .json(saved_search_to_json(search));
        let response = self.transport.send(&request)?;
        if !matches!(response.status, 200 | 201) {
            return Err(format!("the Server answered {}", response.status));
        }
        // A create must say which id it made: without one the Saved search
        // could never be updated, so it counts as failed.
        match (response.body["id"].as_i64(), search.id) {
            (Some(id), _) | (None, Some(id)) => Ok(Some(id)),
            (None, None) => Err("the Server did not return an id".into()),
        }
    }

    /// The Server's Public URL (`GET /api/v1/version`, a public call); `None`
    /// when it has none, does not answer or answers something else.
    fn public_url(&self, server: &str) -> Option<String> {
        let request = Request::new(
            Method::Get,
            endpoint(server, "/api/v1/version"),
            DISCOVERY_TIMEOUT,
        );
        let response = self.transport.send(&request).ok()?;
        (response.status == 200)
            .then(|| response.body["public_url"].as_str().map(str::to_string))
            .flatten()
            .filter(|url| !url.is_empty())
    }

    /// The text "Copy link" puts on the clipboard: one Hit link per line,
    /// each on its own Server's Public URL, else the address the Server is
    /// reached at. Each Server is asked once.
    pub fn hit_links_text(&self, links: &[ServerHitLink]) -> String {
        let mut servers: Vec<&str> = links.iter().map(|l| l.server.as_str()).collect();
        servers.sort_unstable();
        servers.dedup();
        // The Servers are asked at the same time: a slow one costs one timeout, not one each.
        let origins: HashMap<&str, String> = std::thread::scope(|scope| {
            let asked: Vec<_> = servers
                .iter()
                .map(|&server| (server, scope.spawn(move || self.public_url(server))))
                .collect();
            asked
                .into_iter()
                .map(|(server, answer)| {
                    let url = answer.join().ok().flatten();
                    (server, url.unwrap_or_else(|| server.to_string()))
                })
                .collect()
        });
        links
            .iter()
            .map(|l| l.link.to_url(&origins[l.server.as_str()]))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Records that the model abandoned the search `generation` of `source`.
    pub fn cancel(&self, generation: u64, source: &SourceId) {
        let mut cancelled = self.cancelled.lock().unwrap();
        let highest = cancelled.entry(source.clone()).or_insert(generation);
        *highest = (*highest).max(generation);
        drop(cancelled);
        // Close the requests in flight, a silent stream included.
        if let Some(running) = self.running.lock().unwrap().get(source) {
            for (_, signal) in running.iter().filter(|(g, _)| *g <= generation) {
                signal.cancel();
            }
        }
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
    /// local Query that does not parse does. `time_zone` is the searcher's
    /// IANA zone from the `StartServerSearch` command, sent with the request
    /// so calendar dates count days there (ADR 0013).
    pub fn run(
        &self,
        generation: u64,
        source: &SourceId,
        query: &str,
        order: Order,
        time_zone: Option<&str>,
        emit: &mut dyn FnMut(SearchWindowEvent),
    ) {
        let signal = CancelSignal::default();
        self.running
            .lock()
            .unwrap()
            .entry(source.clone())
            .or_default()
            .push((generation, signal.clone()));
        // A cancel that came before the request was registered.
        if self.is_cancelled(generation, source) {
            signal.cancel();
        }
        let search = RegisteredSearch {
            generation,
            source,
            query,
            order,
            time_zone,
        };
        self.run_registered(&search, &signal, emit);
        if let Some(running) = self.running.lock().unwrap().get_mut(source) {
            running.retain(|(g, _)| *g != generation);
        }
    }

    fn run_registered(
        &self,
        search: &RegisteredSearch<'_>,
        signal: &CancelSignal,
        emit: &mut dyn FnMut(SearchWindowEvent),
    ) {
        let RegisteredSearch {
            generation,
            source,
            query,
            order,
            time_zone,
        } = *search;
        let Some(s) = self
            .sources
            .read()
            .unwrap()
            .iter()
            .find(|s| &s.id == source)
            .cloned()
        else {
            return;
        };
        let conn = &s.conn;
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
        .bearer(conn.bearer())
        .header("Accept", SEARCH_ACCEPT)
        .json(search_body(query, &s.database, order, time_zone));
        let mut next_offset = 0u64;
        loop {
            let reply = if next_offset == 0 {
                // The first answer may be a stream instead of a page.
                let mut stream = StreamState::default();
                let reply = self
                    .transport
                    .send_streaming(&request, signal, &mut |line| {
                        !self.is_cancelled(generation, source)
                            && stream.line(line, generation, source, started, emit)
                            && !self.is_cancelled(generation, source)
                    });
                match reply {
                    Ok(StreamReply::Cancelled) => return,
                    Ok(StreamReply::Lines) => {
                        if !self.is_cancelled(generation, source) && !stream.done {
                            if stream.started {
                                emit(SearchWindowEvent::StreamCutOff {
                                    generation,
                                    source: source.clone(),
                                });
                            } else {
                                fail(emit);
                            }
                        }
                        return;
                    }
                    Ok(StreamReply::Json(response)) => Ok(response),
                    Err(e) => Err(e),
                }
            } else {
                self.transport.send(&request)
            };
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
                // The Server answered: its token (or guest access) is no longer
                // valid, which is not an unreachable Server.
                Ok(Response { status: 401, .. }) => {
                    emit(SearchWindowEvent::ServerSearchUnauthorized {
                        generation,
                        source: source.clone(),
                    });
                    return;
                }
                // `rate_limited` and `too_many_searches` alike
                Ok(Response {
                    status: 429,
                    retry_after,
                    ..
                }) => {
                    emit(SearchWindowEvent::ServerSearchRateLimited {
                        generation,
                        source: source.clone(),
                        retry_after_secs: retry_after.unwrap_or(1).max(1),
                    });
                    return;
                }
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
            .bearer(conn.bearer());
        }
    }
}

/// Where an NDJSON stream stands while its lines arrive.
#[derive(Default)]
struct StreamState {
    /// The header arrived: the model knows the search is a stream.
    started: bool,
    /// The trailer arrived.
    done: bool,
}

impl StreamState {
    /// Turns one NDJSON line into events; `false` stops reading (the trailer
    /// came, or the line was not JSON, which ends the stream as cut off).
    fn line(
        &mut self,
        line: &str,
        generation: u64,
        source: &SourceId,
        started_at: std::time::Instant,
        emit: &mut dyn FnMut(SearchWindowEvent),
    ) -> bool {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        match value["type"].as_str() {
            Some("header") if !self.started => {
                self.started = true;
                emit(SearchWindowEvent::StreamStarted {
                    generation,
                    source: source.clone(),
                });
            }
            Some("hits") if self.started => {
                let hits = value["hits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|h| serde_json::from_value::<WireHit>(h.clone()).ok())
                    .map(Hit::from)
                    .collect();
                emit(SearchWindowEvent::StreamBatchReceived {
                    generation,
                    source: source.clone(),
                    hits,
                });
            }
            Some("trailer") if self.started => {
                self.done = true;
                emit(SearchWindowEvent::SearchTimed {
                    generation,
                    source: source.clone(),
                    elapsed_ms: started_at.elapsed().as_millis() as u64,
                });
                emit(SearchWindowEvent::StreamTrailerReceived {
                    generation,
                    source: source.clone(),
                    total: value["total"].as_u64().unwrap_or(0),
                    capped: value["capped"].as_bool().unwrap_or(false),
                    complete: value["complete"].as_bool().unwrap_or(false),
                });
                return false;
            }
            // Unknown line types are ignored, so the Server can add some.
            _ => {}
        }
        true
    }
}

pub fn endpoint(base: &str, path: &str) -> String {
    format!("{}{path}", base.trim_end_matches('/'))
}

/// The body of `POST /api/v1/search`: `sort` is `ranked` or a column name, and
/// `direction` (`asc` or `desc`) accompanies a column. `time_zone` is the
/// searcher's IANA zone.
fn search_body(query: &str, database: &str, order: Order, time_zone: Option<&str>) -> Value {
    let mut body = json!({"query": query, "databases": [database]});
    if let Some(zone) = time_zone {
        body["time_zone"] = json!(zone);
    }
    match order {
        Order::Ranked => body["sort"] = json!("ranked"),
        Order::By(key, direction) => {
            body["sort"] = json!(key.wire_name());
            body["direction"] = json!(direction.wire_name());
        }
    }
    body
}

/// Numbers the Copy link requests so that a result overtaken by a newer
/// request is dropped instead of landing on the clipboard last.
#[derive(Debug, Default)]
pub struct CopyOrder {
    latest: std::sync::atomic::AtomicU64,
}

impl CopyOrder {
    /// No request yet.
    pub const fn new() -> CopyOrder {
        CopyOrder {
            latest: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Runs `work` as the newest request; `None` when a newer one began meanwhile.
    pub fn run<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        use std::sync::atomic::Ordering::SeqCst;
        let mine = self.latest.fetch_add(1, SeqCst) + 1;
        let result = work();
        (self.latest.load(SeqCst) == mine).then_some(result)
    }
}
