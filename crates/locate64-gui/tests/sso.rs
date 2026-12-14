//! The OIDC sign-in flow of the Settings host: a loopback listener, the
//! system browser (here a closure that plays the browser), the code exchange
//! and the answers, against a scripted Server.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use locate64_core::settings_window::SignInFailure;
use locate64_gui::clock::{Clock, ManualClock, SystemClock};
use locate64_gui::desktop::PlatformError;
use locate64_gui::server::TransportError;
use locate64_gui::server::{CancelSignal, Method, Request, Response, Transport};
use locate64_gui::sso::SsoFlow;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SERVER: &str = "http://srv.test";
const TIMEOUT: Duration = Duration::from_secs(10);

type Handler = Box<dyn Fn(&Request) -> Result<Response, TransportError> + Send + Sync>;

/// A Server whose answers a closure scripts; it keeps what it was asked.
struct Scripted {
    seen: Arc<Mutex<Vec<Request>>>,
    handler: Handler,
}

impl Transport for Scripted {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        self.seen.lock().unwrap().push(request.clone());
        (self.handler)(request)
    }
}

fn reply(status: u16, body: Value) -> Result<Response, TransportError> {
    Ok(Response {
        status,
        body,
        cookie: None,
        retry_after: None,
    })
}

/// A Server with SSO: the probe (a redeem without a code) is refused as a bad
/// request, a redeem answers with `redeemed`.
fn server_with(
    redeemed: impl Fn() -> Result<Response, TransportError> + Send + Sync + 'static,
) -> (Scripted, Arc<Mutex<Vec<Request>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let handler: Handler = Box::new(move |request| {
        let code = request.body.as_ref().and_then(|b| b["code"].as_str());
        match code {
            Some("") => reply(400, json!({"code": "invalid_request"})),
            _ => redeemed(),
        }
    });
    (
        Scripted {
            seen: seen.clone(),
            handler,
        },
        seen,
    )
}

fn minted() -> Result<Response, TransportError> {
    reply(
        200,
        json!({"username": "alice", "token_id": 7, "token": "l64_minted"}),
    )
}

/// The redeem requests among what the Server saw.
fn redeems(seen: &Arc<Mutex<Vec<Request>>>) -> Vec<Request> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|r| r.body.as_ref().is_some_and(|b| b["code"] != ""))
        .cloned()
        .collect()
}

/// One plain HTTP GET; the status and the body.
fn get(url: &str) -> (u16, String) {
    let url = reqwest::Url::parse(url).unwrap();
    let mut stream = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
    let target = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        url.host_str().unwrap()
    )
    .unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let status = text.split(' ').nth(1).unwrap().parse().unwrap();
    (status, text)
}

/// What the browser was asked to open.
struct Opened {
    params: HashMap<String, String>,
}

impl Opened {
    fn of(url: &str) -> Opened {
        let url = reqwest::Url::parse(url).unwrap();
        assert_eq!(url.path(), "/api/v1/oidc/login");
        Opened {
            params: url.query_pairs().into_owned().collect(),
        }
    }

    /// The loopback address with `query` as the browser's redirect would add it.
    fn callback(&self, query: &str) -> String {
        format!("{}?{query}", self.params["loopback"])
    }
}

/// Runs the flow with `browser` handling the URL it opens (on a thread of
/// its own, as a real browser is concurrent).
fn run(
    server: &Scripted,
    timeout: Duration,
    cancel: &CancelSignal,
    browser: impl Fn(Opened) + Send + Sync + 'static,
) -> Result<locate64_gui::sso::SsoToken, SignInFailure> {
    run_on(&SystemClock, None, server, timeout, cancel, browser)
}

/// [`run`] with the flow's timeout counted on `clock`.
fn run_on(
    clock: &dyn Clock,
    listener_closed: Option<&dyn Fn()>,
    server: &Scripted,
    timeout: Duration,
    cancel: &CancelSignal,
    browser: impl Fn(Opened) + Send + Sync + 'static,
) -> Result<locate64_gui::sso::SsoToken, SignInFailure> {
    let browser = Arc::new(browser);
    let threads = Mutex::new(Vec::new());
    let open = |url: &str| {
        let (browser, opened) = (browser.clone(), Opened::of(url));
        threads
            .lock()
            .unwrap()
            .push(std::thread::spawn(move || browser(opened)));
        Ok(())
    };
    let result = SsoFlow {
        transport: server,
        open_url: &open,
        timeout,
        cancel,
        clock,
        listener_closed,
    }
    .sign_in(SERVER, "desktop");
    // what the browser saw is complete once it has finished
    for thread in threads.into_inner().unwrap() {
        thread.join().unwrap();
    }
    result
}

#[test]
fn a_callback_with_the_right_state_is_redeemed_for_a_token() {
    let (server, seen) = server_with(minted);
    let page = Arc::new(Mutex::new(None));
    let sink = page.clone();
    let result = run(&server, TIMEOUT, &CancelSignal::default(), move |o| {
        let query = format!("code=handoff-1&state={}", o.params["state"]);
        *sink.lock().unwrap() = Some(get(&o.callback(&query)));
        // the PKCE challenge the browser was given belongs to the redeem's verifier
        assert_eq!(o.params["code_challenge"].len(), 43);
    })
    .unwrap();

    assert_eq!(result.username, "alice");
    assert_eq!(result.token_id, 7);
    assert_eq!(result.token.expose(), "l64_minted");
    let redeems = redeems(&seen);
    assert_eq!(redeems.len(), 1);
    let (redeem, opened) = (&redeems[0], page.lock().unwrap().clone().unwrap());
    assert_eq!(redeem.method, Method::Post);
    assert_eq!(redeem.url, "http://srv.test/api/v1/oidc/token");
    let body = redeem.body.as_ref().unwrap();
    assert_eq!(body["code"], "handoff-1");
    assert_eq!(body["token_name"], "desktop");
    assert_eq!(opened.0, 200);
    assert!(opened.1.contains("close this tab"), "{}", opened.1);
    assert!(
        !opened.1.contains("handoff-1"),
        "the page must not echo the code"
    );
}

#[test]
fn the_browser_is_sent_a_challenge_of_the_verifier_the_redeem_proves() {
    let (server, seen) = server_with(minted);
    let challenge = Arc::new(Mutex::new(String::new()));
    let sink = challenge.clone();
    run(&server, TIMEOUT, &CancelSignal::default(), move |o| {
        *sink.lock().unwrap() = o.params["code_challenge"].clone();
        assert!(o.params["state"].len() >= 16);
        let query = format!("code=c&state={}", o.params["state"]);
        get(&o.callback(&query));
    })
    .unwrap();
    let verifier = redeems(&seen)[0].body.as_ref().unwrap()["code_verifier"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(verifier.len() >= 43);
    let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    assert_eq!(*challenge.lock().unwrap(), expected);
}

#[test]
fn the_loopback_is_an_ephemeral_port_on_127_0_0_1() {
    let (server, _) = server_with(minted);
    let loopback = Arc::new(Mutex::new(String::new()));
    let sink = loopback.clone();
    run(&server, TIMEOUT, &CancelSignal::default(), move |o| {
        *sink.lock().unwrap() = o.params["loopback"].clone();
        get(&o.callback(&format!("code=c&state={}", o.params["state"])));
    })
    .unwrap();
    let url = reqwest::Url::parse(&loopback.lock().unwrap()).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert!(url.port().is_some_and(|p| p > 1024));
}

#[test]
fn a_callback_with_another_state_is_refused_and_never_redeemed() {
    let (server, seen) = server_with(minted);
    let answer = Arc::new(Mutex::new(None));
    let sink = answer.clone();
    // The clock moves to the timeout once the foreign callback is answered.
    let answered = Arc::new(AtomicBool::new(false));
    let clock = ManualClock::new();
    let done = answered.clone();
    clock.advance_waits_while(move || done.load(Ordering::SeqCst));
    let done = answered.clone();
    let result = run_on(
        &clock,
        None,
        &server,
        Duration::from_millis(600),
        &CancelSignal::default(),
        move |o| {
            *sink.lock().unwrap() = Some(get(&o.callback("code=stolen&state=not-the-state")));
            done.store(true, Ordering::SeqCst);
        },
    );
    assert_eq!(result.unwrap_err(), SignInFailure::TimedOut);
    assert!(
        redeems(&seen).is_empty(),
        "a foreign code is never redeemed"
    );
    assert_eq!(answer.lock().unwrap().as_ref().unwrap().0, 400);
}

#[test]
fn a_stray_request_does_not_end_the_wait_for_the_real_callback() {
    let (server, seen) = server_with(minted);
    let result = run(&server, TIMEOUT, &CancelSignal::default(), |o| {
        assert_eq!(get(&o.callback("code=stolen&state=wrong")).0, 400);
        let base = o.params["loopback"].replace("/callback", "/favicon.ico");
        assert_eq!(get(&base).0, 404);
        get(&o.callback(&format!("code=right&state={}", o.params["state"])));
    });
    assert_eq!(result.unwrap().token.expose(), "l64_minted");
    assert_eq!(redeems(&seen).len(), 1);
    assert_eq!(redeems(&seen)[0].body.as_ref().unwrap()["code"], "right");
}

#[test]
fn a_connection_that_says_nothing_does_not_block_the_callback() {
    let (server, _) = server_with(minted);
    let result = run(&server, TIMEOUT, &CancelSignal::default(), |o| {
        // a browser's speculative connection: open, silent
        let url = reqwest::Url::parse(&o.params["loopback"]).unwrap();
        let _idle = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
        get(&o.callback(&format!("code=c&state={}", o.params["state"])));
    });
    assert!(result.is_ok());
}

#[test]
fn a_browser_with_long_headers_gets_the_page_and_not_a_reset_connection() {
    let (server, _) = server_with(minted);
    let (page, shown) = std::sync::mpsc::channel();
    let result = run(&server, TIMEOUT, &CancelSignal::default(), move |o| {
        let target = o.callback(&format!("code=c&state={}", o.params["state"]));
        let url = reqwest::Url::parse(&target).unwrap();
        let mut stream =
            TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
        write!(
            stream,
            "GET {}?{} HTTP/1.1\r\nHost: localhost\r\nCookie: {}\r\n\r\n",
            url.path(),
            url.query().unwrap(),
            "c".repeat(6000),
        )
        .unwrap();
        let mut text = String::new();
        let read = stream.read_to_string(&mut text);
        page.send((read.is_ok(), text)).unwrap();
    });
    assert!(result.is_ok());
    let (whole, text) = shown.recv().unwrap();
    assert!(whole, "the connection was reset: {text:?}");
    assert!(text.contains("Return to locate64"), "{text}");
}

#[test]
fn without_a_callback_the_flow_times_out_and_closes_the_listener() {
    let (server, seen) = server_with(minted);
    // Nothing ever comes back from the browser: the clock jumps to the timeout.
    let clock = ManualClock::new();
    clock.advance_waits_while(|| true);
    let started = clock.now();
    let closed = AtomicBool::new(false);
    let result = run_on(
        &clock,
        Some(&|| closed.store(true, Ordering::SeqCst)),
        &server,
        Duration::from_millis(300),
        &CancelSignal::default(),
        |_| {},
    );
    assert_eq!(result.unwrap_err(), SignInFailure::TimedOut);
    assert!(clock.now() - started >= Duration::from_millis(300));
    assert!(redeems(&seen).is_empty());
    assert!(closed.load(Ordering::SeqCst), "the listener is closed");
}

#[test]
fn cancelling_ends_the_wait_and_closes_the_listener() {
    let (server, seen) = server_with(minted);
    let cancel = CancelSignal::default();
    let trigger = cancel.clone();
    let closed = AtomicBool::new(false);
    let result = run_on(
        &SystemClock,
        Some(&|| closed.store(true, Ordering::SeqCst)),
        &server,
        TIMEOUT,
        &cancel,
        move |_| trigger.cancel(),
    );
    assert_eq!(result.unwrap_err(), SignInFailure::Cancelled);
    assert!(closed.load(Ordering::SeqCst), "the listener is closed");
    assert!(redeems(&seen).is_empty());
}

#[test]
fn a_cancel_before_the_browser_opens_never_opens_it() {
    let (server, _) = server_with(minted);
    let cancel = CancelSignal::default();
    cancel.cancel();
    let open = |_: &str| -> Result<(), PlatformError> { panic!("the browser must not open") };
    let result = SsoFlow {
        transport: &server,
        open_url: &open,
        timeout: TIMEOUT,
        cancel: &cancel,
        clock: &SystemClock,
        listener_closed: None,
    }
    .sign_in(SERVER, "desktop");
    assert_eq!(result.unwrap_err(), SignInFailure::Cancelled);
}

#[test]
fn an_error_redirect_is_a_refusal_and_is_not_redeemed() {
    let (server, seen) = server_with(minted);
    let page = Arc::new(Mutex::new(None));
    let sink = page.clone();
    let result = run(&server, TIMEOUT, &CancelSignal::default(), move |o| {
        let query = format!("error=oidc_denied&state={}", o.params["state"]);
        *sink.lock().unwrap() = Some(get(&o.callback(&query)));
    });
    assert_eq!(result.unwrap_err(), SignInFailure::SsoRefused);
    assert!(redeems(&seen).is_empty());
    assert!(
        page.lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .1
            .contains("close this tab")
    );
}

#[test]
fn an_error_redirect_with_another_state_is_ignored() {
    let (server, _) = server_with(minted);
    let answered = Arc::new(AtomicBool::new(false));
    let clock = ManualClock::new();
    let done = answered.clone();
    clock.advance_waits_while(move || done.load(Ordering::SeqCst));
    let result = run_on(
        &clock,
        None,
        &server,
        Duration::from_millis(400),
        &CancelSignal::default(),
        move |o| {
            get(&o.callback("error=oidc_denied&state=forged"));
            answered.store(true, Ordering::SeqCst);
        },
    );
    assert_eq!(result.unwrap_err(), SignInFailure::TimedOut);
}

#[test]
fn a_code_the_server_will_not_redeem_is_a_refusal() {
    let (server, _) = server_with(|| reply(400, json!({"code": "invalid_grant"})));
    let result = run(&server, TIMEOUT, &CancelSignal::default(), |o| {
        get(&o.callback(&format!("code=c&state={}", o.params["state"])));
    });
    assert_eq!(result.unwrap_err(), SignInFailure::SsoRefused);
}

#[test]
fn an_unexpected_redeem_answer_is_a_server_error() {
    let (server, _) = server_with(|| reply(500, json!({})));
    let result = run(&server, TIMEOUT, &CancelSignal::default(), |o| {
        get(&o.callback(&format!("code=c&state={}", o.params["state"])));
    });
    assert_eq!(result.unwrap_err(), SignInFailure::ServerError);
}

#[test]
fn a_server_lost_during_the_redeem_is_unreachable() {
    let (server, _) = server_with(|| Err("connection reset".into()));
    let result = run(&server, TIMEOUT, &CancelSignal::default(), |o| {
        get(&o.callback(&format!("code=c&state={}", o.params["state"])));
    });
    assert_eq!(result.unwrap_err(), SignInFailure::Unreachable);
}

#[test]
fn a_server_without_oidc_is_unavailable_and_no_browser_opens() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let server = Scripted {
        seen: seen.clone(),
        handler: Box::new(|_| reply(404, json!({}))),
    };
    let open = |_: &str| -> Result<(), PlatformError> { panic!("the browser must not open") };
    let result = SsoFlow {
        transport: &server,
        open_url: &open,
        timeout: TIMEOUT,
        cancel: &CancelSignal::default(),
        clock: &SystemClock,
        listener_closed: None,
    }
    .sign_in(SERVER, "desktop");
    assert_eq!(result.unwrap_err(), SignInFailure::SsoUnavailable);
}

#[test]
fn an_unreachable_server_is_reported_before_the_browser_opens() {
    let server = Scripted {
        seen: Arc::default(),
        handler: Box::new(|_| Err("refused".into())),
    };
    let open = |_: &str| -> Result<(), PlatformError> { panic!("the browser must not open") };
    let result = SsoFlow {
        transport: &server,
        open_url: &open,
        timeout: TIMEOUT,
        cancel: &CancelSignal::default(),
        clock: &SystemClock,
        listener_closed: None,
    }
    .sign_in(SERVER, "desktop");
    assert_eq!(result.unwrap_err(), SignInFailure::Unreachable);
}

#[test]
fn a_browser_that_cannot_open_is_unavailable() {
    let (server, _) = server_with(minted);
    let open = |_: &str| Err(PlatformError::NoHandler);
    let result = SsoFlow {
        transport: &server,
        open_url: &open,
        timeout: TIMEOUT,
        cancel: &CancelSignal::default(),
        clock: &SystemClock,
        listener_closed: None,
    }
    .sign_in(SERVER, "desktop");
    assert_eq!(result.unwrap_err(), SignInFailure::SsoUnavailable);
}

#[test]
fn a_cancel_during_the_probe_never_opens_the_browser() {
    let cancel = CancelSignal::default();
    let trigger = cancel.clone();
    let server = Scripted {
        seen: Arc::default(),
        handler: Box::new(move |_| {
            trigger.cancel();
            reply(400, json!({"code": "invalid_request"}))
        }),
    };
    let open = |_: &str| -> Result<(), PlatformError> { panic!("the browser must not open") };
    let result = SsoFlow {
        transport: &server,
        open_url: &open,
        timeout: TIMEOUT,
        cancel: &cancel,
        clock: &SystemClock,
        listener_closed: None,
    }
    .sign_in(SERVER, "desktop");
    assert_eq!(result.unwrap_err(), SignInFailure::Cancelled);
}

#[test]
fn the_page_does_not_claim_a_sign_in_that_has_not_happened_yet() {
    let (server, _) = server_with(minted);
    let page = Arc::new(Mutex::new(String::new()));
    let sink = page.clone();
    run(&server, TIMEOUT, &CancelSignal::default(), move |o| {
        let query = format!("code=c&state={}", o.params["state"]);
        *sink.lock().unwrap() = get(&o.callback(&query)).1.to_lowercase();
    })
    .unwrap();
    let page = page.lock().unwrap();
    assert!(page.contains("close this tab"));
    assert!(!page.contains("signed in"), "{page}");
}

#[test]
fn a_server_url_that_is_not_http_is_refused_before_anything_is_sent() {
    let server = Scripted {
        seen: Arc::default(),
        handler: Box::new(|_| panic!("nothing may be sent")),
    };
    let open = |_: &str| -> Result<(), PlatformError> { panic!("the browser must not open") };
    for url in [
        "file:///etc/passwd",
        "ftp://srv.test",
        "javascript:alert(1)",
    ] {
        let result = SsoFlow {
            transport: &server,
            open_url: &open,
            timeout: TIMEOUT,
            cancel: &CancelSignal::default(),
            clock: &SystemClock,
            listener_closed: None,
        }
        .sign_in(url, "desktop");
        assert_eq!(result.unwrap_err(), SignInFailure::ServerError, "{url}");
    }
}
