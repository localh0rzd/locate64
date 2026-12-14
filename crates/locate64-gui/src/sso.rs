//! Signing in through a Server's OIDC provider from the desktop: the system
//! browser does the provider's part, the Server hands the result back to a
//! listener on the loopback, and the code it carries is redeemed for an API
//! token (server/16).
//!
//! The flow has no knowledge of the settings model. The browser opener and
//! the Server's transport are injected, so the whole of it runs in a test.

use crate::clock::Clock;
use crate::desktop::PlatformError;
use crate::server::{CancelSignal, Method, Request, Transport, endpoint};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use locate64_core::settings_window::{Secret, SignInFailure};
use rand::RngExt;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// How long the user gets to sign in at the provider.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Time allowed for one request to the Server.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a connection to the listener may take to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a connection may take in all to send its request head.
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
/// How many connections are read at once; further ones are dropped.
const MAX_CONNECTIONS: usize = 64;
/// The longest request head the listener reads. Generous: a browser sends the
/// cookies of every service that ever ran on this host.
const MAX_HEAD: usize = 64 * 1024;
/// How often the wait looks at the clock and the cancel signal.
const POLL: Duration = Duration::from_millis(20);
/// The loopback path the Server redirects the browser to.
const CALLBACK_PATH: &str = "/callback";

/// An API token the Server minted for the signed-in User.
#[derive(Debug)]
pub struct SsoToken {
    /// The User the Server mapped the provider's subject to.
    pub username: String,
    /// The token's id, for revoking it.
    pub token_id: i64,
    /// The token itself.
    pub token: Secret,
}

/// One OIDC sign-in.
pub struct SsoFlow<'a> {
    /// Reaches the Server.
    pub transport: &'a dyn Transport,
    /// Opens a URL in the system's browser.
    pub open_url: &'a dyn Fn(&str) -> Result<(), PlatformError>,
    /// How long to wait for the browser to come back.
    pub timeout: Duration,
    /// Ends the wait.
    pub cancel: &'a CancelSignal,
    /// The time `timeout` is counted in.
    pub clock: &'a dyn Clock,
    /// Called when the loopback listener has been closed (for tests).
    #[doc(hidden)]
    pub listener_closed: Option<&'a dyn Fn()>,
}

impl SsoFlow<'_> {
    /// Signs in to the Server at `server_url` and mints an API token named
    /// `token_name`. Blocks until the browser has come back, the timeout has
    /// passed or the flow is cancelled; the loopback listener lives no longer.
    pub fn sign_in(&self, server_url: &str, token_name: &str) -> Result<SsoToken, SignInFailure> {
        if self.cancel.is_cancelled() {
            return Err(SignInFailure::Cancelled);
        }
        let server = parse_server(server_url)?;
        // Before a browser tab is opened for nothing: has the Server SSO at all?
        self.probe(server_url)?;
        let listener = Listener {
            socket: Some(
                TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                    .map_err(|_| SignInFailure::SsoUnavailable)?,
            ),
            closed: self.listener_closed,
        };
        listener
            .socket()
            .set_nonblocking(true)
            .map_err(|_| SignInFailure::SsoUnavailable)?;
        let port = listener
            .socket()
            .local_addr()
            .map_err(|_| SignInFailure::SsoUnavailable)?
            .port();
        let verifier = random_text();
        let state = random_text();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let login = login_url(server, port, &challenge, &state);
        // the user may have cancelled while the probe was out
        if self.cancel.is_cancelled() {
            return Err(SignInFailure::Cancelled);
        }
        (self.open_url)(&login).map_err(|_| SignInFailure::SsoUnavailable)?;
        let code = self.wait_for_code(listener.socket(), &state)?;
        drop(listener);
        // a cancel that came with the callback must not mint a token
        if self.cancel.is_cancelled() {
            return Err(SignInFailure::Cancelled);
        }
        self.redeem(server_url, &code, &verifier, token_name)
    }

    /// A redeem without a code: a Server with OIDC refuses it as a bad
    /// request and spends nothing, one without answers 404.
    fn probe(&self, server_url: &str) -> Result<(), SignInFailure> {
        let probe = self
            .redeem_request(server_url)
            .json(json!({"code": "", "code_verifier": "", "token_name": ""}));
        match self.transport.send(&probe) {
            Err(_) => Err(SignInFailure::Unreachable),
            Ok(r) if r.status == 404 => Err(SignInFailure::SsoUnavailable),
            Ok(_) => Ok(()),
        }
    }

    fn redeem_request(&self, server_url: &str) -> Request {
        Request::new(
            Method::Post,
            endpoint(server_url, "/api/v1/oidc/token"),
            REQUEST_TIMEOUT,
        )
    }

    fn redeem(
        &self,
        server_url: &str,
        code: &str,
        verifier: &str,
        token_name: &str,
    ) -> Result<SsoToken, SignInFailure> {
        let request = self
            .redeem_request(server_url)
            .json(json!({"code": code, "code_verifier": verifier, "token_name": token_name}));
        let response = self
            .transport
            .send(&request)
            .map_err(|_| SignInFailure::Unreachable)?;
        match response.status {
            200 => {
                let body = &response.body;
                match (
                    body["username"].as_str(),
                    body["token_id"].as_i64(),
                    body["token"].as_str(),
                ) {
                    (Some(username), Some(token_id), Some(token)) => Ok(SsoToken {
                        username: username.to_string(),
                        token_id,
                        token: Secret::new(token),
                    }),
                    _ => Err(SignInFailure::ServerError),
                }
            }
            404 => Err(SignInFailure::SsoUnavailable),
            400 if response.body["code"] == "invalid_grant" => Err(SignInFailure::SsoRefused),
            _ => Err(SignInFailure::ServerError),
        }
    }

    /// Accepts connections until one is the Server's redirect with this
    /// `state`; the code it carries. Anything else is answered and ignored.
    fn wait_for_code(&self, listener: &TcpListener, state: &str) -> Result<String, SignInFailure> {
        let deadline = self.clock.now() + self.timeout;
        let (heads, received) = mpsc::channel();
        let readers = Arc::new(AtomicUsize::new(0));
        loop {
            if self.cancel.is_cancelled() {
                return Err(SignInFailure::Cancelled);
            }
            if self.clock.now() >= deadline {
                return Err(SignInFailure::TimedOut);
            }
            match listener.accept() {
                Ok((stream, _)) => {
                    // each connection is read on a thread of its own: a browser's
                    // silent speculative connection must not hold the real one up
                    if readers.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                        readers.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    let (heads, readers) = (heads.clone(), readers.clone());
                    std::thread::spawn(move || {
                        if let Some(head) = read_head(stream) {
                            let _ = heads.send(head);
                        }
                        readers.fetch_sub(1, Ordering::SeqCst);
                    });
                    continue;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return Err(SignInFailure::SsoUnavailable),
            }
            let Ok((request, mut stream)) = received.recv_timeout(self.clock.real_wait(POLL))
            else {
                continue;
            };
            match classify(&request, state) {
                Callback::Code(code) => {
                    respond(
                        &mut stream,
                        200,
                        "Return to locate64. You can close this tab.",
                    );
                    return Ok(code);
                }
                Callback::Refused => {
                    respond(
                        &mut stream,
                        200,
                        "The sign-in was refused. You can close this tab.",
                    );
                    return Err(SignInFailure::SsoRefused);
                }
                Callback::NotFound => respond(&mut stream, 404, "Not found."),
                Callback::Foreign => {
                    respond(&mut stream, 400, "This is not the sign-in that is pending.")
                }
            }
        }
    }
}

/// The loopback listener; reports to `closed` once the socket is closed.
struct Listener<'a> {
    socket: Option<TcpListener>,
    closed: Option<&'a dyn Fn()>,
}

impl Listener<'_> {
    fn socket(&self) -> &TcpListener {
        self.socket.as_ref().expect("closed only on drop")
    }
}

impl Drop for Listener<'_> {
    fn drop(&mut self) {
        self.socket = None;
        if let Some(closed) = self.closed {
            closed();
        }
    }
}

/// What a request to the listener is.
enum Callback {
    /// The Server's redirect with the handoff code.
    Code(String),
    /// The Server's redirect with an error.
    Refused,
    /// Not the callback path (a favicon, say).
    NotFound,
    /// Other `state`, no code, or not a `GET`: not this sign-in's answer.
    Foreign,
}

fn classify((method, target): &(String, String), state: &str) -> Callback {
    let Ok(url) = reqwest::Url::parse(&format!("http://localhost{target}")) else {
        return Callback::Foreign;
    };
    if url.path() != CALLBACK_PATH {
        return Callback::NotFound;
    }
    let param = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    if method != "GET" || param("state").as_deref() != Some(state) {
        return Callback::Foreign;
    }
    if param("error").is_some() {
        return Callback::Refused;
    }
    match param("code").filter(|c| !c.is_empty()) {
        Some(code) => Callback::Code(code),
        None => Callback::Foreign,
    }
}

/// Reads the head of a request and returns the method and the target. All of
/// the head: closing a connection with unread bytes resets it, and the browser
/// shows an error in place of the answer. A client that stops after the request
/// line is answered all the same.
fn read_head(mut stream: TcpStream) -> Option<((String, String), TcpStream)> {
    stream.set_nonblocking(false).ok()?;
    let deadline = Instant::now() + HEAD_DEADLINE;
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < MAX_HEAD {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        // a zero timeout is an error
        let wait = READ_TIMEOUT.min(left).max(Duration::from_millis(1));
        stream.set_read_timeout(Some(wait)).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => head.extend_from_slice(&chunk[..n]),
        }
    }
    if !head.windows(2).any(|w| w == b"\r\n") {
        return None;
    }
    let line = String::from_utf8_lossy(&head);
    let mut words = line.lines().next()?.split(' ');
    let (method, target) = (words.next()?, words.next()?);
    Some(((method.to_string(), target.to_string()), stream))
}

fn respond(stream: &mut TcpStream, status: u16, message: &str) {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Bad Request",
    };
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>locate64</title></head>\
         <body><p>{message}</p></body></html>"
    );
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

/// The Server's base URL, which must be `http` or `https`: it is handed to
/// the system's browser.
fn parse_server(server_url: &str) -> Result<reqwest::Url, SignInFailure> {
    reqwest::Url::parse(&endpoint(server_url, "/api/v1/oidc/login"))
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or(SignInFailure::ServerError)
}

/// The Server's login URL with the loopback, the PKCE challenge and the state.
fn login_url(mut url: reqwest::Url, port: u16, challenge: &str, state: &str) -> String {
    url.query_pairs_mut()
        .append_pair(
            "loopback",
            &format!("http://127.0.0.1:{port}{CALLBACK_PATH}"),
        )
        .append_pair("code_challenge", challenge)
        .append_pair("state", state);
    url.to_string()
}

/// 32 random bytes as 43 URL-safe characters: a PKCE verifier, or a state.
fn random_text() -> String {
    URL_SAFE_NO_PAD.encode(rand::rng().random::<[u8; 32]>())
}
