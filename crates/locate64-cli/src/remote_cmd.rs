//! `locate64 remote login` and `remote search`: the CLI as a client of a
//! Server. Sign-in produces an API token kept in a `0600` file beside the
//! config (the config's `[servers]` table records the Server, the User, the
//! token's id and, for a self-signed certificate, its pinned fingerprint).
//! `remote search` takes the same flags and prints in the same formats as
//! `search`, through the same code.
use crate::cli::{Cli, LoginArgs, RemoteAction, RemoteArgs, RemoteSearchArgs};
use crate::output::write_hits;
use crate::search_cmd::{NO_USABLE_INDEX, composed_query, query_error_at, sort_key};
use crate::{Failure, emit, resolve_config_path, shell_word};
use hyper::Method;
use locate64_client::{Client, ClientError, Reply, Request, Trust};
use locate64_core::search_window::sort_hits;
use locate64_core::{
    Config, Direction, Fingerprint, Hit, Order, ServerDef, TokenStorage, WireHit, WriteMode,
    normalise_server_url, replace_user_file, token_file_path,
};
use serde_json::{Value, json};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthStr;

/// Exit status when the user must run `remote login` again (the token is
/// missing or the Server no longer accepts it); 0, 1 and 2 are those of
/// `search`.
const EXIT_SIGN_IN: u8 = 3;

/// The name the API token gets on the Server.
const TOKEN_NAME: &str = "locate64 CLI";

pub fn run(cli: &Cli, args: &RemoteArgs) -> Result<u8, Failure> {
    match &args.action {
        RemoteAction::Login(login) => self::login(cli, login),
        RemoteAction::Search(search) => self::search(cli, search),
        RemoteAction::List => self::list(cli),
        RemoteAction::Sync(sync) => crate::sync_cmd::run(cli, sync),
    }
}

/// Why a remote command stopped.
pub(crate) enum Stop {
    Error(String),
    /// The user must sign in again; the text says how.
    SignIn(String),
}

impl From<String> for Stop {
    fn from(m: String) -> Stop {
        Stop::Error(m)
    }
}

impl From<Failure> for Stop {
    fn from(f: Failure) -> Stop {
        Stop::Error(f.0)
    }
}

/// Reports `stop` the way the other commands do: an error (exit 2) or the
/// sign-in message (exit 3).
pub(crate) fn finish(result: Result<u8, Stop>) -> Result<u8, Failure> {
    match result {
        Ok(code) => Ok(code),
        Err(Stop::Error(m)) => Err(Failure(m)),
        Err(Stop::SignIn(m)) => {
            tracing::error!("error: {m}");
            Ok(EXIT_SIGN_IN)
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, Failure> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

/// The config file's text; empty when there is none yet.
pub(crate) fn read_config_text(path: &Path) -> Result<String, Failure> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(Failure(format!(
            "cannot read config {}: {e}",
            path.display()
        ))),
    }
}

pub(crate) fn config_dir(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// ` --config FILE` when the user passed one, to repeat in hints.
fn config_hint(cli: &Cli) -> String {
    cli.config
        .as_ref()
        .map(|p| format!(" --config {}", shell_word(p)))
        .unwrap_or_default()
}

/// The command that signs in to `url`; for a Guest Server, the one that adds
/// it again as the Guest.
pub(crate) fn login_hint(cli: &Cli, url: &str, guest: bool) -> String {
    format!(
        "locate64 remote login {}{}{}",
        shell_word(Path::new(url)),
        if guest { " --guest" } else { "" },
        config_hint(cli)
    )
}

/// What a client error means for the user, for the Server at `url`.
pub(crate) fn explain(cli: &Cli, url: &str, guest: bool, e: ClientError) -> String {
    match e {
        ClientError::Failed(m) => m,
        ClientError::Untrusted {
            fingerprint,
            reason,
        } => format!(
            "the certificate of {url} is not trusted ({reason}; SHA-256 fingerprint {fingerprint}); \
             run `{}` to check and pin it",
            login_hint(cli, url, guest)
        ),
        ClientError::Changed { pinned, presented } => format!(
            "the certificate of {url} has changed and was refused\n  pinned:    {pinned}\n  presented: {presented}\n\
             If you expect the change, remove `tls_fingerprint` from [servers.\"{url}\"] in the config \
             and run `{}` again; if not, someone may be intercepting the connection",
            login_hint(cli, url, guest)
        ),
    }
}

// ---- list ----

/// The columns of `remote list`: the default marker, then the five named in
/// the header.
const LIST_COLUMNS: usize = 6;

fn list(cli: &Cli) -> Result<u8, Failure> {
    let (_, _, servers) = load_servers(cli)?;
    if servers.is_empty() {
        tracing::info!(
            "no Servers stored; run `locate64 remote login <url>{}`",
            config_hint(cli)
        );
        return Ok(0);
    }
    let default = pick_server(cli, &servers, None, Pick::Search)
        .ok()
        .map(|s| s.url);
    let mut rows: Vec<[String; LIST_COLUMNS]> =
        vec![["", "SERVER", "USER", "STATE", "CERT", "SYNCED"].map(String::from)];
    for s in &servers {
        let state = if s.guest {
            "guest"
        } else if s.token_id.is_some() {
            "signed in"
        } else {
            "signed out"
        };
        let synced: Vec<&str> = s.synced.iter().map(|d| d.database.as_str()).collect();
        rows.push([
            if default.as_deref() == Some(s.url.as_str()) {
                "*"
            } else {
                ""
            }
            .to_string(),
            s.url.clone(),
            if s.guest || s.username.is_empty() {
                "-".to_string()
            } else {
                s.username.clone()
            },
            state.to_string(),
            if s.tls_fingerprint.is_some() {
                "pinned"
            } else {
                "system"
            }
            .to_string(),
            if synced.is_empty() {
                "-".to_string()
            } else {
                synced.join(",")
            },
        ]);
    }
    let mut widths = [0usize; LIST_COLUMNS];
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(UnicodeWidthStr::width(cell.as_str()));
        }
    }
    emit(|out| {
        for row in &rows {
            let mut line = String::new();
            for (i, (cell, w)) in row.iter().zip(widths).enumerate() {
                line.push_str(cell);
                if i + 1 < LIST_COLUMNS {
                    let pad = w - UnicodeWidthStr::width(cell.as_str());
                    line.push_str(&" ".repeat(pad + 2));
                }
            }
            writeln!(out, "{line}")?;
        }
        Ok(())
    })?;
    Ok(0)
}

/// The config's path and text and the Servers in it; a config that does not
/// parse is an error.
pub(crate) fn load_servers(cli: &Cli) -> Result<(PathBuf, String, Vec<ServerDef>), Failure> {
    let config_path = resolve_config_path(cli)?;
    let text = read_config_text(&config_path)?;
    let servers = Config::parse_servers(&text)
        .map_err(|e| Failure(format!("{}: {e}", config_path.display())))?;
    Ok((config_path, text, servers))
}

// ---- login ----

fn login(cli: &Cli, args: &LoginArgs) -> Result<u8, Failure> {
    finish(try_login(cli, args))
}

fn try_login(cli: &Cli, args: &LoginArgs) -> Result<u8, Stop> {
    let url = normalise_server_url(&args.url).ok_or_else(|| {
        Failure(format!(
            "`{}` is not a Server URL (http:// or https://, then a host)",
            args.url
        ))
    })?;
    let (config_path, text, servers) = load_servers(cli)?;
    let known = servers.into_iter().find(|s| s.url == url);
    if args.guest {
        return login_as_guest(cli, args, &url, &config_path, &text, known.as_ref());
    }
    let rt = runtime()?;

    let (trust, new_pin) = rt.block_on(resolve_trust(cli, &url, known.as_ref(), args))?;
    let client = Client::new(&url, trust).map_err(|e| explain(cli, &url, false, e))?;
    let previous_token = known.as_ref().and_then(|s| s.token_id);

    let username = match &args.username {
        Some(u) => u.clone(),
        None => prompt_line("Username: ")?,
    };
    let password = if args.password_stdin {
        read_stdin_line()?
    } else {
        read_password("Password: ")?
    };

    let (token_id, token, session) = rt
        .block_on(sign_in_and_create_token(&client, &username, &password))
        .map_err(|e| match e {
            SignInError::Client(e) => explain(cli, &url, false, e),
            SignInError::Refused(m) => m,
        })?;

    let stored = store_login(
        &config_path,
        &text,
        &ServerDef {
            url: url.clone(),
            username: username.clone(),
            token_id: Some(token_id),
            token_storage: TokenStorage::File,
            // `None` leaves a stored pin alone
            tls_fingerprint: new_pin.clone(),
            remap: Vec::new(),
            synced: Vec::new(),
            guest: false,
        },
        &token,
    );
    // Only now, with the new token safely kept, the old one goes; and the
    // session was only a means to get the token. Both are best effort.
    let old = stored.is_ok().then_some(previous_token).flatten();
    rt.block_on(end_session(&client, &session, old));
    let token_path = stored?;

    println!(
        "Signed in to {url} as {username}; the API token is stored in {}",
        token_path.display()
    );
    if known
        .as_ref()
        .is_some_and(|s| s.token_storage == TokenStorage::Keychain)
    {
        tracing::info!(
            "note: the token is now stored in a file; the OS keychain entry for {url} is no longer used"
        );
    }
    if new_pin.is_some() {
        println!(
            "The Server's certificate is pinned in {}",
            config_path.display()
        );
    }
    Ok(0)
}

/// `login --guest`: checks that the Server has guest access on and records it
/// with no token. A Server this client is signed in to is left alone: the
/// stored token is not given up for the Guest without being asked.
fn login_as_guest(
    cli: &Cli,
    args: &LoginArgs,
    url: &str,
    config_path: &Path,
    text: &str,
    known: Option<&ServerDef>,
) -> Result<u8, Stop> {
    if let Some(known) = known.filter(|s| s.token_id.is_some()) {
        return Err(Stop::Error(format!(
            "this client is signed in to {url} as {}; to use the Guest instead, remove \
             [servers.\"{url}\"] from {} first",
            known.username,
            config_path.display()
        )));
    }
    let rt = runtime()?;
    let (trust, new_pin) = rt.block_on(resolve_trust(cli, url, known, args))?;
    let client = Client::new(url, trust).map_err(|e| explain(cli, url, true, e))?;
    let info = rt
        .block_on(server_info(&client, url))
        .map_err(|e| match e {
            InfoError::Client(e) => explain(cli, url, true, e),
            InfoError::Other(m) => m,
        })?;
    match info {
        Some(ServerInfo {
            guest_access: true,
            guest_has_access,
        }) => {
            let updated = Config::with_server(text, &guest_server_def(url, new_pin.clone()))
                .map_err(|e| Failure(format!("{}: {e}", config_path.display())))?;
            write_config(config_path, &updated)?;
            println!("Added {url} as the Guest; no token is stored");
            if !guest_has_access {
                tracing::info!(
                    "note: the Guest can see nothing on {url} yet; an Admin gives it Access rules"
                );
            }
            if new_pin.is_some() {
                println!(
                    "The Server's certificate is pinned in {}",
                    config_path.display()
                );
            }
            Ok(0)
        }
        Some(_) => Err(Stop::Error(format!(
            "guest access is off on {url}; sign in with `{}`",
            login_hint(cli, url, false)
        ))),
        None => Err(Stop::Error(format!(
            "{url} does not offer guest access (it has no server-info)"
        ))),
    }
}

/// What `GET /api/v1/server-info` says about guest access.
struct ServerInfo {
    guest_access: bool,
    guest_has_access: bool,
}

enum InfoError {
    Client(ClientError),
    /// The Server answered, but not with its info.
    Other(String),
}

impl From<ClientError> for InfoError {
    fn from(e: ClientError) -> Self {
        InfoError::Client(e)
    }
}

/// `GET /api/v1/server-info`, or `None` for a Server without that endpoint
/// (a 404); any other status is reported as it is.
async fn server_info(client: &Client, url: &str) -> Result<Option<ServerInfo>, InfoError> {
    let reply = client
        .send(Request::new(Method::GET, "/api/v1/server-info"))
        .await?;
    match reply.status {
        200 => {}
        404 => return Ok(None),
        429 => {
            return Err(InfoError::Other(rate_limited_text(url, reply.retry_after)));
        }
        status => {
            return Err(InfoError::Other(api_error(
                status,
                &reply.error_body().await?,
            )));
        }
    }
    let body = reply.json().await?;
    Ok(Some(ServerInfo {
        guest_access: body["guest_access"].as_bool().unwrap_or(false),
        guest_has_access: body["guest_has_access"].as_bool().unwrap_or(false),
    }))
}

/// A Server added as the Guest: no User, no token. A `None` pin leaves a
/// stored one alone.
fn guest_server_def(url: &str, tls_fingerprint: Option<Fingerprint>) -> ServerDef {
    ServerDef {
        url: url.to_string(),
        username: String::new(),
        token_id: None,
        token_storage: TokenStorage::File,
        tls_fingerprint,
        remap: Vec::new(),
        synced: Vec::new(),
        guest: true,
    }
}

/// Replaces the config file with `text`.
fn write_config(config_path: &Path, text: &str) -> Result<(), Failure> {
    replace_user_file(config_path, text.as_bytes(), WriteMode::KeepExisting).map_err(|e| {
        Failure(format!(
            "cannot write config {}: {e}",
            config_path.display()
        ))
    })
}

/// Whom to trust for the Server at `url`, and the fingerprint of a
/// certificate that got pinned just now (`None` when nothing new is pinned).
/// Done before any credentials are asked for.
async fn resolve_trust(
    cli: &Cli,
    url: &str,
    known: Option<&ServerDef>,
    args: &LoginArgs,
) -> Result<(Trust, Option<Fingerprint>), Stop> {
    if let Some(pin) = known.and_then(|s| s.tls_fingerprint.clone()) {
        let trust = Trust::Pinned(pin);
        probe(url, trust.clone())
            .await
            .map_err(|e| explain(cli, url, args.guest, e))?;
        return Ok((trust, None));
    }
    let (fingerprint, reason) = match probe(url, Trust::System).await {
        Ok(()) => return Ok((Trust::System, None)),
        Err(ClientError::Untrusted {
            fingerprint,
            reason,
        }) => (fingerprint, reason),
        Err(e) => return Err(Stop::Error(explain(cli, url, args.guest, e))),
    };
    eprintln!("The certificate of {url} is not trusted by the system: {reason}.");
    eprintln!("SHA-256 fingerprint: {fingerprint}");
    match &args.fingerprint {
        Some(accepted) if *accepted == fingerprint => {}
        Some(accepted) => {
            return Err(Stop::Error(format!(
                "--fingerprint {accepted} is not the certificate's fingerprint {fingerprint}; \
                 nothing was pinned"
            )));
        }
        None => {
            // stdin carries the password with --password-stdin, and a script
            // has nobody to ask
            if args.password_stdin || !std::io::stdin().is_terminal() {
                return Err(Stop::Error(
                    "to pin this certificate without being asked, pass `--fingerprint` \
                     with the fingerprint above"
                        .into(),
                ));
            }
            let answer = prompt_line("Pin this certificate and trust it from now on? [y/N] ")?;
            if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                return Err(Stop::Error("the certificate was not pinned".into()));
            }
        }
    }
    let trust = Trust::Pinned(fingerprint.clone());
    probe(url, trust.clone())
        .await
        .map_err(|e| explain(cli, url, args.guest, e))?;
    Ok((trust, Some(fingerprint)))
}

/// Asks `/healthz`, to find out whether the certificate is accepted and
/// whether this is a locate64 Server at all.
async fn probe(url: &str, trust: Trust) -> Result<(), ClientError> {
    let client = Client::new(url, trust)?;
    let reply = client.send(Request::new(Method::GET, "/healthz")).await?;
    match reply.status {
        200 => Ok(()),
        status => Err(ClientError::Failed(format!(
            "{url} does not look like a locate64 Server (GET /healthz returned {status})"
        ))),
    }
}

enum SignInError {
    Client(ClientError),
    Refused(String),
}

impl From<ClientError> for SignInError {
    fn from(e: ClientError) -> Self {
        SignInError::Client(e)
    }
}

/// The error text of an API error body: its code and any problem.
fn api_error(status: u16, body: &Value) -> String {
    let code = body["code"].as_str().unwrap_or("unknown_error");
    match body["args"]["problem"].as_str() {
        Some(problem) => format!("the Server refused the request ({status} {code}): {problem}"),
        None => format!("the Server refused the request ({status} {code})"),
    }
}

/// Writes the token file and the config entry; returns the token file's path.
fn store_login(
    config_path: &Path,
    config_text: &str,
    def: &ServerDef,
    token: &str,
) -> Result<PathBuf, Failure> {
    let token_path = token_file_path(&config_dir(config_path), &def.url);
    replace_user_file(&token_path, token.as_bytes(), WriteMode::Private).map_err(|e| {
        Failure(format!(
            "cannot store the token in {}: {e}",
            token_path.display()
        ))
    })?;
    let updated = Config::with_server(config_text, def)
        .map_err(|e| Failure(format!("{}: {e}", config_path.display())))?;
    write_config(config_path, &updated)?;
    Ok(token_path)
}

/// Removes the mark `[servers."<url>".synced.<database>]` from the config,
/// keeping the rest of the file as it is; whether there was one.
pub(crate) fn remove_synced_mark(
    config_path: &Path,
    config_text: &str,
    url: &str,
    database: &str,
) -> Result<bool, Failure> {
    let updated = Config::without_synced(config_text, url, database)
        .map_err(|e| Failure(format!("{}: {e}", config_path.display())))?;
    if updated == config_text {
        return Ok(false);
    }
    write_config(config_path, &updated)?;
    Ok(true)
}

/// Revokes the token `old` (if any) and signs the session out, ignoring
/// failures.
async fn end_session(client: &Client, session: &str, old: Option<i64>) {
    if let Some(old) = old {
        let mut revoke = Request::new(Method::DELETE, format!("/api/v1/tokens/{old}"));
        revoke.cookie = Some(session);
        if let Ok(reply) = client.send(revoke).await {
            let _ = reply.bytes().await;
        }
    }
    let mut end = Request::new(Method::DELETE, "/api/v1/session");
    end.cookie = Some(session);
    if let Ok(reply) = client.send(end).await {
        let _ = reply.bytes().await;
    }
}

/// Signs in and creates an API token; returns the new token's id and value
/// and the session cookie, which the caller ends with [`end_session`].
async fn sign_in_and_create_token(
    client: &Client,
    username: &str,
    password: &str,
) -> Result<(i64, String, String), SignInError> {
    let mut request = Request::new(Method::POST, "/api/v1/session");
    request.json = Some(json!({"username": username, "password": password}));
    let reply = client.send(request).await?;
    let (status, cookie) = (reply.status, reply.session_cookie());
    let body = reply.error_body().await?;
    match (status, cookie) {
        (200, Some(cookie)) => {
            let mut request = Request::new(Method::POST, "/api/v1/tokens");
            request.cookie = Some(&cookie);
            request.json = Some(json!({"name": TOKEN_NAME}));
            let reply = client.send(request).await?;
            let status = reply.status;
            let created = if status == 201 {
                Ok(reply.json().await?)
            } else {
                Err(reply.error_body().await?)
            };
            match created {
                Ok(body) => match (body["id"].as_i64(), body["token"].as_str()) {
                    (Some(id), Some(token)) => Ok((id, token.to_string(), cookie)),
                    _ => {
                        end_session(client, &cookie, None).await;
                        Err(SignInError::Client(ClientError::Failed(
                            "the Server sent a malformed token response".into(),
                        )))
                    }
                },
                Err(body) => {
                    end_session(client, &cookie, None).await;
                    Err(SignInError::Refused(api_error(status, &body)))
                }
            }
        }
        (401, _) => Err(SignInError::Refused(
            "the Server refused the username or password".into(),
        )),
        (429, _) => Err(SignInError::Refused(
            "too many sign-in attempts; wait a moment and try again".into(),
        )),
        _ => Err(SignInError::Refused(api_error(status, &body))),
    }
}

// ---- prompts ----

fn read_stdin_line() -> Result<String, Failure> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

fn prompt_line(prompt: &str) -> Result<String, Failure> {
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    read_stdin_line()
}

/// Terminal echo off while it lives; the settings come back on drop, also
/// when a panic unwinds.
#[cfg(unix)]
struct EchoOff {
    original: libc::termios,
}

#[cfg(unix)]
impl EchoOff {
    fn new() -> Result<EchoOff, Failure> {
        let fail = || Failure("cannot turn off echo on the terminal".into());
        // SAFETY: `tcgetattr` fills the zeroed struct for stdin's descriptor
        // before it is used.
        let original = unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) != 0 {
                return Err(fail());
            }
            t
        };
        let mut silent = original;
        silent.c_lflag &= !libc::ECHO;
        // SAFETY: a valid termios on stdin's descriptor.
        if unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &silent) } != 0 {
            return Err(fail());
        }
        Ok(EchoOff { original })
    }
}

#[cfg(unix)]
impl Drop for EchoOff {
    fn drop(&mut self) {
        // SAFETY: restores the settings read in `new`.
        if unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &self.original) } != 0 {
            tracing::warn!("warning: could not restore the terminal's echo; run `stty echo`");
        }
    }
}

/// Asks for the password without echoing it.
#[cfg(unix)]
fn read_password(prompt: &str) -> Result<String, Failure> {
    if !std::io::stdin().is_terminal() {
        return Err(Failure(
            "there is no terminal to ask for the password; pass --password-stdin and \
             put the password on standard input"
                .into(),
        ));
    }
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let line = {
        let _echo = EchoOff::new()?;
        read_stdin_line()
    };
    eprintln!();
    line
}

#[cfg(not(unix))]
fn read_password(_prompt: &str) -> Result<String, Failure> {
    Err(Failure(
        "asking for a password is not supported here; pass --password-stdin and put the \
         password on standard input"
            .into(),
    ))
}

// ---- search ----

fn search(cli: &Cli, args: &RemoteSearchArgs) -> Result<u8, Failure> {
    // A malformed Query is reported the same way as in `search`, without a
    // round trip.
    let (composed, _) = composed_query(&args.search)?;
    finish(try_search(cli, args, &composed))
}

fn try_search(cli: &Cli, args: &RemoteSearchArgs, query: &str) -> Result<u8, Stop> {
    let (config_path, _, servers) = load_servers(cli)?;
    let server = pick_server(cli, &servers, args.server.as_deref(), Pick::Search)?;
    let token = read_token(cli, &config_dir(&config_path), &server)?;
    let trust = match server.tls_fingerprint.clone() {
        Some(pin) => Trust::Pinned(pin),
        None => Trust::System,
    };
    let client =
        Client::new(&server.url, trust).map_err(|e| explain(cli, &server.url, server.guest, e))?;
    let rt = runtime()?;
    let sign_in = || Stop::SignIn(unauthorized_text(cli, &server));
    let found = rt
        .block_on(fetch(&client, &token, query, &args.search))
        .map_err(|e| match e {
            FetchError::Client(e) => Stop::Error(explain(cli, &server.url, server.guest, e)),
            FetchError::Error(m) => Stop::Error(m),
            FetchError::Query { problem, position } => {
                Stop::Error(query_error_at(&problem, position, query).0)
            }
            FetchError::SignIn => sign_in(),
            FetchError::RateLimited(wait) => Stop::Error(rate_limited_text(&server.url, wait)),
        })?;
    found.warnings.iter().for_each(|w| tracing::warn!("{w}"));
    // Nothing found, or Databases that could not be searched: is there
    // anything that can be searched at all?
    let nothing_found = args.search.db.is_empty() && found.total == 0;
    if !found.unusable.is_empty() || nothing_found {
        rt.block_on(check_searchable(
            &client,
            &token,
            &args.search.db,
            &found.unusable,
        ))
        .map_err(|e| match e {
            FetchError::Client(e) => Stop::Error(explain(cli, &server.url, server.guest, e)),
            FetchError::SignIn => sign_in(),
            FetchError::RateLimited(wait) => Stop::Error(rate_limited_text(&server.url, wait)),
            FetchError::Error(m) => Stop::Error(m),
            FetchError::Query { problem, .. } => Stop::Error(problem),
        })?;
    }

    if args.search.count {
        emit(|o| writeln!(o, "{}", found.total))?;
        return Ok(u8::from(found.total == 0));
    }
    emit(|o| write_hits(o, &found.hits, args.search.format()))?;
    Ok(u8::from(found.hits.is_empty()))
}

/// What a 401 means for the user of `server`.
pub(crate) fn unauthorized_text(cli: &Cli, server: &ServerDef) -> String {
    if server.token_id.is_some() {
        format!(
            "the Server {} does not accept the stored token (it was revoked or has expired); \
             run `{}`",
            server.url,
            login_hint(cli, &server.url, false)
        )
    } else {
        format!(
            "the Server {} does not serve the Guest (guest access is off); sign in with `{}`",
            server.url,
            login_hint(cli, &server.url, false)
        )
    }
}

/// What a 429 means: the Guest searched too often.
fn rate_limited_text(url: &str, wait: Option<u64>) -> String {
    match wait {
        Some(secs) => format!("too many searches on {url}; try again in {secs} s"),
        None => format!("too many searches on {url}; try again in a moment"),
    }
}

/// Fails unless some searched Database has a usable Index: the ones named by
/// `--db`, else every Database the User can see, minus the `unusable` ones.
async fn check_searchable(
    client: &Client,
    token: &str,
    named: &[String],
    unusable: &[String],
) -> Result<(), FetchError> {
    let searched: Vec<String> = if named.is_empty() {
        let mut request = Request::new(Method::GET, "/api/v1/databases");
        request.bearer = bearer(token);
        let reply = client.send(request).await?;
        match reply.status {
            200 => {}
            401 => return Err(FetchError::SignIn),
            429 => return Err(FetchError::RateLimited(reply.retry_after)),
            status => {
                return Err(FetchError::Error(api_error(
                    status,
                    &reply.error_body().await?,
                )));
            }
        }
        let list: Vec<String> = reply.json().await?.as_array().map_or_else(Vec::new, |a| {
            a.iter()
                .filter_map(|d| d["name"].as_str().map(str::to_string))
                .collect()
        });
        if list.is_empty() {
            return Err(FetchError::Error(
                "the Server has no databases you can search".into(),
            ));
        }
        list
    } else {
        named.to_vec()
    };
    if searched.iter().any(|d| !unusable.contains(d)) {
        Ok(())
    } else {
        Err(FetchError::Error(NO_USABLE_INDEX.into()))
    }
}

/// What the Server is picked for.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pick {
    /// A search: a Server not stored is searched as the Guest (nothing is
    /// stored), and a stored Guest Server counts.
    Search,
    /// A sync: needs a User, so a Guest Server is no choice.
    Sync,
}

/// The Server to use: the one asked for, else the default one.
///
/// The default for a search is the only stored Server; with several, the only
/// one signed in to as a User. The default for a sync is the only one signed
/// in to as a User. A Guest Server asked for by name is returned as it is.
pub(crate) fn pick_server(
    cli: &Cli,
    servers: &[ServerDef],
    requested: Option<&str>,
    pick: Pick,
) -> Result<ServerDef, Stop> {
    if let Some(requested) = requested {
        let url = normalise_server_url(requested)
            .ok_or_else(|| Failure(format!("`{requested}` is not a Server URL")))?;
        if let Some(found) = servers.iter().find(|s| s.url == url) {
            return Ok(found.clone());
        }
        if pick == Pick::Search {
            return Ok(guest_server_def(&url, None));
        }
        return Err(Stop::SignIn(format!(
            "not signed in to {url}; run `{}`",
            login_hint(cli, &url, false)
        )));
    }
    let signed_in = |s: &&ServerDef| s.token_id.is_some();
    let candidates: Vec<&ServerDef> = match pick {
        Pick::Search if servers.len() > 1 => servers.iter().filter(signed_in).collect(),
        Pick::Search => servers.iter().collect(),
        Pick::Sync => servers.iter().filter(signed_in).collect(),
    };
    match candidates.as_slice() {
        [one] => Ok((*one).clone()),
        // the one stored Server is a Guest: sync says what it needs
        [] if pick == Pick::Sync && servers.len() == 1 => Ok(servers[0].clone()),
        [] if pick == Pick::Search && servers.iter().any(|s| s.guest) => Err(Stop::Error(format!(
            "several Servers are stored and none is signed in to as a User; \
             choose one with --server: {}",
            server_urls(servers)
        ))),
        [] => Err(Stop::SignIn(format!(
            "not signed in to any Server; run `locate64 remote login <url>{}`",
            config_hint(cli)
        ))),
        many => Err(Stop::Error(format!(
            "several Servers are signed in to; choose one with --server: {}",
            server_urls(&many.iter().map(|s| (*s).clone()).collect::<Vec<_>>())
        ))),
    }
}

fn server_urls(servers: &[ServerDef]) -> String {
    servers
        .iter()
        .map(|s| s.url.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The stored API token of `server`.
pub(crate) fn read_token(cli: &Cli, config_dir: &Path, server: &ServerDef) -> Result<String, Stop> {
    let again = |why: &str| {
        Stop::SignIn(format!(
            "{why} for {}; run `{}`",
            server.url,
            login_hint(cli, &server.url, false)
        ))
    };
    if server.guest {
        // the Guest has no token: nothing is sent
        return Ok(String::new());
    }
    if server.token_id.is_none() {
        return Err(again("not signed in"));
    }
    if server.token_storage == TokenStorage::Keychain {
        return Err(again(
            "the token is kept in the OS keychain, which the CLI cannot read; sign in again to keep one in a file",
        ));
    }
    let text = std::fs::read_to_string(token_file_path(config_dir, &server.url))
        .map_err(|_| again("the stored token is missing"))?;
    let token = text.trim();
    if token.is_empty() {
        return Err(again("the stored token is empty"));
    }
    Ok(token.to_string())
}

/// The bearer token to send: none for the Guest.
pub(crate) fn bearer(token: &str) -> Option<&str> {
    (!token.is_empty()).then_some(token)
}

enum FetchError {
    Client(ClientError),
    /// The Server answered 429; the wait in seconds from `Retry-After`.
    RateLimited(Option<u64>),
    Error(String),
    /// The Server found the Query malformed.
    Query {
        problem: String,
        position: usize,
    },
    SignIn,
}

impl From<ClientError> for FetchError {
    fn from(e: ClientError) -> Self {
        FetchError::Client(e)
    }
}

/// What a Server search came back with, in output order.
struct Found {
    hits: Vec<Hit>,
    /// The number of Hits the Server found (a lower bound when capped).
    total: u64,
    warnings: Vec<String>,
    /// Databases the Server could not search.
    unusable: Vec<String>,
}

fn warning_text(w: &Value) -> String {
    let database = w["database"].as_str().unwrap_or("?");
    match w["kind"].as_str() {
        Some("never_updated") => {
            format!("warning: database `{database}` has no index yet on the Server")
        }
        Some("unreadable") => format!(
            "warning: database `{database}` is unreadable on the Server: {}",
            w["message"].as_str().unwrap_or("")
        ),
        Some("source_unavailable") => format!(
            "warning: source `{}` is not available on the Server",
            w["source"].as_str().unwrap_or("?")
        ),
        _ => format!("warning: the Server reported: {w}"),
    }
}

const CAPPED_WARNING: &str =
    "warning: the Server cut the result at its limit; refine the Query for the rest";

/// The warnings of a page or a trailer (its `warnings` and `capped`), as
/// text for stderr, and the Databases among them that could not be searched.
fn result_warnings(result: &Value) -> (Vec<String>, Vec<String>) {
    let list = result["warnings"].as_array().map_or(&[][..], Vec::as_slice);
    let mut texts: Vec<String> = list.iter().map(warning_text).collect();
    if result["capped"].as_bool().unwrap_or(false) {
        texts.push(CAPPED_WARNING.to_string());
    }
    let unusable = list
        .iter()
        .filter(|w| matches!(w["kind"].as_str(), Some("never_updated" | "unreadable")))
        .filter_map(|w| w["database"].as_str().map(str::to_string))
        .collect();
    (texts, unusable)
}

fn hits_of(array: &Value) -> Result<Vec<Hit>, FetchError> {
    let malformed = |what: String| FetchError::Error(format!("the Server sent a malformed {what}"));
    array
        .as_array()
        .ok_or_else(|| malformed("result (no `hits` list)".into()))?
        .iter()
        .map(|h| {
            serde_json::from_value::<WireHit>(h.clone())
                .map(Hit::from)
                .map_err(|e| malformed(format!("Hit: {e}")))
        })
        .collect()
}

/// Runs the search on the Server, following pages or a stream, and returns
/// the Hits in the order the flags ask for, cut to `--limit`.
async fn fetch(
    client: &Client,
    token: &str,
    query: &str,
    args: &crate::cli::SearchArgs,
) -> Result<Found, FetchError> {
    let direction = if args.reverse {
        Direction::Descending
    } else {
        Direction::Ascending
    };
    let order = match args.sort {
        None => Order::Ranked,
        Some(s) => Order::By(sort_key(s), direction),
    };
    let mut request = Request::new(Method::POST, "/api/v1/search");
    request.bearer = bearer(token);
    let mut body = json!({
        "query": query,
        "sort": match order {
            Order::Ranked => "ranked",
            Order::By(key, _) => key.wire_name(),
        },
        "direction": direction.wire_name(),
    });
    // Calendar dates count days in the searcher's zone (ADR 0013); the Server
    // uses UTC when none is named.
    if let Some(zone) = locate64_core::QueryZone::system().name() {
        body["time_zone"] = json!(zone);
    }
    request.json = Some(body);
    let reply = client.send(request).await?;
    match reply.status {
        200 => {}
        401 => return Err(FetchError::SignIn),
        429 => return Err(FetchError::RateLimited(reply.retry_after)),
        status => {
            let body = reply.error_body().await?;
            return Err(match (body["code"].as_str(), body["position"].as_u64()) {
                (Some("invalid_query"), Some(position)) => FetchError::Query {
                    problem: body["args"]["problem"].as_str().unwrap_or("").to_string(),
                    position: position as usize,
                },
                _ => FetchError::Error(api_error(status, &body)),
            });
        }
    }
    let limit = args.limit.unwrap_or(usize::MAX);
    if reply.is_ndjson() {
        stream(reply, order, limit).await
    } else {
        pages(client, token, reply, limit, args.count).await
    }
}

/// A paged result: the first page is in `first`; later pages are fetched
/// until `limit` Hits are in (or, for a count, not at all).
async fn pages(
    client: &Client,
    token: &str,
    first: Reply,
    limit: usize,
    count_only: bool,
) -> Result<Found, FetchError> {
    let mut page = first.json().await?;
    let total = page["total"]
        .as_u64()
        .ok_or_else(|| FetchError::Error("the Server sent a malformed result (no total)".into()))?;
    let (mut warnings, unusable) = result_warnings(&page);
    let mut hits = hits_of(&page["hits"])?;
    let id = page["result_id"].as_str().map(str::to_string);
    while !count_only && hits.len() < limit && (hits.len() as u64) < total {
        let Some(id) = &id else {
            warnings.push("warning: the Server kept no later pages of this result".into());
            break;
        };
        let mut request = Request::new(
            Method::GET,
            format!("/api/v1/search/{id}?offset={}", hits.len()),
        );
        request.bearer = bearer(token);
        let reply = client.send(request).await?;
        match reply.status {
            200 => {}
            401 => return Err(FetchError::SignIn),
            429 => return Err(FetchError::RateLimited(reply.retry_after)),
            410 => {
                return Err(FetchError::Error(
                    "the Server dropped the result before all pages were read; run the search again"
                        .into(),
                ));
            }
            status => {
                let body = reply.error_body().await?;
                return Err(FetchError::Error(api_error(status, &body)));
            }
        }
        page = reply.json().await?;
        let more = hits_of(&page["hits"])?;
        if more.is_empty() {
            break;
        }
        hits.extend(more);
    }
    hits.truncate(limit);
    Ok(Found {
        hits,
        total,
        warnings,
        unusable,
    })
}

/// A Streaming response: the Hits arrive unsorted, so they are sorted here.
async fn stream(reply: Reply, order: Order, limit: usize) -> Result<Found, FetchError> {
    let mut lines = reply.lines();
    let mut hits: Vec<Hit> = Vec::new();
    let mut trailer: Option<Value> = None;
    while let Some(line) = lines.next().await? {
        let value: Value = serde_json::from_slice(&line)
            .map_err(|e| FetchError::Error(format!("the Server sent a malformed line: {e}")))?;
        match value["type"].as_str() {
            Some("hits") => hits.extend(hits_of(&value["hits"])?),
            Some("trailer") => trailer = Some(value),
            _ => {}
        }
    }
    let Some(trailer) = trailer else {
        return Err(FetchError::Error(
            "the Server's stream ended before it finished; run the search again".into(),
        ));
    };
    sort_hits(order, &mut hits);
    let total = hits.len() as u64;
    hits.truncate(limit);
    let (warnings, unusable) = result_warnings(&trailer);
    Ok(Found {
        hits,
        total,
        warnings,
        unusable,
    })
}
