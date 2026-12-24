//! A small HTTP(S) client for a Server's `/api/v1`, with certificate pinning.
//!
//! TLS is rustls with the `aws-lc-rs` provider, which prefers the hybrid
//! post-quantum key exchange X25519MLKEM768, and the bundled web PKI roots, so
//! the static musl image needs neither OpenSSL nor a CA bundle. A Server with
//! a self-signed certificate is trusted only by its pinned SHA-256
//! fingerprint ([`Trust::Pinned`]); a certificate that is neither trusted
//! nor pinned is reported with its fingerprint ([`ClientError::Untrusted`]) so
//! that the caller can ask the user before pinning it.
//!
//! Redirects are not followed, and secrets never appear in an error message.
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request as HttpRequest};
use hyper_util::rt::TokioIo;
use locate64_core::{ErrorList, Fingerprint};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, RootCertStore, SignatureScheme};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use url::Url;

pub mod logging;

/// How long connecting, the TLS handshake and waiting for the response head
/// may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a response body may stay silent (a Streaming search sends batches
/// as it finds Hits).
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// The largest non-streamed response body accepted.
const MAX_BODY: usize = 64 * 1024 * 1024;

/// Whom a client trusts when the Server speaks TLS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Certificates that chain to the bundled web PKI roots.
    System,
    /// Exactly the certificate with this SHA-256 fingerprint.
    Pinned(Fingerprint),
}

/// Why a request could not be made.
#[derive(Debug)]
pub enum ClientError {
    /// No connection or no usable reply.
    Failed(String),
    /// The certificate is not trusted and nothing is pinned; `reason` is why
    /// the roots turned it down.
    Untrusted {
        fingerprint: Fingerprint,
        reason: String,
    },
    /// The certificate is not the pinned one.
    Changed {
        pinned: Fingerprint,
        presented: Fingerprint,
    },
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Failed(m) => f.write_str(m),
            ClientError::Untrusted {
                fingerprint,
                reason,
            } => write!(
                f,
                "the Server's certificate is not trusted ({reason}; SHA-256 fingerprint {fingerprint})"
            ),
            ClientError::Changed { pinned, presented } => write!(
                f,
                "the Server's certificate is not the pinned one: pinned {pinned}, presented {presented}"
            ),
        }
    }
}

fn failed(e: impl fmt::Display) -> ClientError {
    ClientError::Failed(e.to_string())
}

/// Installs aws-lc-rs as the process's default rustls crypto provider, once. HTTP
/// stacks that do not take a provider from us (a plain `reqwest` client) need
/// one; a provider installed by someone else first is left alone.
pub fn install_default_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        let _ = provider.install_default();
    });
}

/// Why the verifier turned a certificate down, carried inside the
/// `rustls::Error` of the handshake (`CertificateError::Other`), so that the
/// error of one request names the certificate that request was shown and no
/// state is shared between requests.
#[derive(Debug)]
struct Refused {
    presented: Fingerprint,
    reason: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "certificate {} refused: {}", self.presented, self.reason)
    }
}

impl std::error::Error for Refused {}

/// The certificate a failed request or handshake was refused with, found in
/// the chain of `error`. An `io::Error` hides its inner error from `source`,
/// so it is looked into with `get_ref`.
fn refusal<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a Refused> {
    let mut current = Some(error);
    while let Some(e) = current {
        let inner = e
            .downcast_ref::<std::io::Error>()
            .and_then(|io| io.get_ref())
            .map(|i| i as &(dyn std::error::Error + 'static));
        for candidate in [Some(e), inner].into_iter().flatten() {
            if let Some(rustls::Error::InvalidCertificate(CertificateError::Other(other))) =
                candidate.downcast_ref::<rustls::Error>()
                && let Some(refused) = other.0.downcast_ref::<Refused>()
            {
                return Some(refused);
            }
        }
        current = inner.or_else(|| e.source());
    }
    None
}

#[derive(Debug)]
struct Verifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
    trust: Trust,
    roots: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let presented = Fingerprint::of_der(end_entity);
        let verdict = match &self.trust {
            // The pin is the trust anchor: name and chain are not looked at.
            Trust::Pinned(pin) if *pin == presented => Ok(ServerCertVerified::assertion()),
            Trust::Pinned(_) => Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            )),
            Trust::System => {
                self.roots
                    .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
            }
        };
        if let Err(rustls::Error::InvalidCertificate(why)) = &verdict {
            return Err(rustls::Error::InvalidCertificate(CertificateError::Other(
                rustls::OtherError(Arc::new(Refused {
                    presented,
                    reason: rustls::Error::InvalidCertificate(why.clone()).to_string(),
                })),
            )));
        }
        verdict
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// One request to the Server.
pub struct Request<'a> {
    pub method: Method,
    /// Under `/api/v1`'s root, e.g. `/api/v1/search`; the base path of the
    /// Server's URL is put in front.
    pub path: String,
    pub bearer: Option<&'a str>,
    /// A session cookie as `name=value`; sent with a CSRF header.
    pub cookie: Option<&'a str>,
    pub json: Option<serde_json::Value>,
    /// More headers to send, as (name, value).
    pub headers: Vec<(&'static str, String)>,
}

impl<'a> Request<'a> {
    pub fn new(method: Method, path: impl Into<String>) -> Request<'a> {
        Request {
            method,
            path: path.into(),
            bearer: None,
            cookie: None,
            json: None,
            headers: Vec::new(),
        }
    }
}

/// A response whose head has arrived.
pub struct Reply {
    pub status: u16,
    /// The `ETag` header, if any.
    pub etag: Option<String>,
    /// The `Retry-After` header in seconds, if it has one.
    pub retry_after: Option<u64>,
    content_type: String,
    set_cookies: Vec<String>,
    body: Incoming,
}

impl Reply {
    /// The `name=value` of the Server's session cookie, if it set one.
    pub fn session_cookie(&self) -> Option<String> {
        self.set_cookies
            .iter()
            .filter_map(|v| v.split(';').next())
            .find(|pair| pair.starts_with("locate64_session="))
            .map(str::to_string)
    }

    /// Whether the body is NDJSON (a Streaming search).
    pub fn is_ndjson(&self) -> bool {
        self.content_type.starts_with("application/x-ndjson")
    }

    /// The whole body.
    pub async fn bytes(mut self) -> Result<Vec<u8>, ClientError> {
        let mut out = Vec::new();
        while let Some(chunk) = self.next_chunk().await? {
            out.extend_from_slice(&chunk);
            if out.len() > MAX_BODY {
                return Err(failed("the response is too large"));
            }
        }
        Ok(out)
    }

    /// The body as JSON; anything else is a malformed response.
    pub async fn json(self) -> Result<serde_json::Value, ClientError> {
        let bytes = self.bytes().await?;
        serde_json::from_slice(&bytes).map_err(|e| {
            failed(format!(
                "the Server sent a malformed response (not JSON: {e})"
            ))
        })
    }

    /// The body of an error response as JSON; `Null` when it is empty or not
    /// JSON (a proxy's error page).
    pub async fn error_body(self) -> Result<serde_json::Value, ClientError> {
        let bytes = self.bytes().await?;
        Ok(serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }

    /// The body line by line, as it arrives.
    pub fn lines(self) -> Lines {
        Lines {
            reply: self,
            buffer: Vec::new(),
            scanned: 0,
            done: false,
        }
    }

    async fn next_chunk(&mut self) -> Result<Option<Bytes>, ClientError> {
        loop {
            let frame = tokio::time::timeout(IDLE_TIMEOUT, self.body.frame())
                .await
                .map_err(|_| failed("the Server stopped sending"))?;
            match frame {
                None => return Ok(None),
                Some(Err(e)) => return Err(failed(format!("the response broke off: {e}"))),
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        return Ok(Some(data));
                    }
                }
            }
        }
    }
}

/// The lines of a response body.
pub struct Lines {
    reply: Reply,
    buffer: Vec<u8>,
    /// How much of `buffer` is known to hold no newline.
    scanned: usize,
    done: bool,
}

impl Lines {
    /// The next non-empty line without its newline; `None` at the end. A line
    /// longer than [`MAX_BODY`] is an error.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, ClientError> {
        loop {
            if let Some(at) = self.buffer[self.scanned..].iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.buffer.drain(..=self.scanned + at).collect();
                self.scanned = 0;
                line.pop();
                if !line.is_empty() {
                    return Ok(Some(line));
                }
                continue;
            }
            self.scanned = self.buffer.len();
            if self.done {
                self.scanned = 0;
                let rest = std::mem::take(&mut self.buffer);
                return Ok((!rest.is_empty()).then_some(rest));
            }
            if self.buffer.len() > MAX_BODY {
                return Err(failed("the Server sent a line that is too long"));
            }
            match self.reply.next_chunk().await? {
                Some(chunk) => self.buffer.extend_from_slice(&chunk),
                None => self.done = true,
            }
        }
    }
}

/// A Server's API at one base URL.
pub struct Client {
    url: Url,
    tls: Option<Tls>,
}

/// The TLS side of a client: what it trusts, and how to read a refusal out of an error.
///
/// Other HTTP stacks (the GUI's `reqwest`) take [`Tls::client_config`] so
/// that every client of the project decides trust the same way, then ask
/// [`Tls::explain`] why a request failed.
pub struct Tls {
    config: Arc<rustls::ClientConfig>,
    connector: TlsConnector,
    trust: Trust,
}

impl Client {
    /// A client for the Server at `base` (`http://` or `https://`, maybe with
    /// a base path). `trust` matters for `https` only.
    pub fn new(base: &str, trust: Trust) -> Result<Client, ClientError> {
        let url = Url::parse(base).map_err(|e| failed(format!("`{base}`: {e}")))?;
        let tls = match url.scheme() {
            "http" => None,
            "https" => Some(Tls::for_trust(trust)?),
            other => return Err(failed(format!("`{other}` is not http or https"))),
        };
        if url.host_str().is_none() {
            return Err(failed(format!("`{base}` has no host")));
        }
        Ok(Client { url, tls })
    }

    /// As [`Client::new`], with `roots` trusted in addition to the bundled web
    /// PKI roots: a stand-in for a publicly trusted CA in tests.
    #[cfg(test)]
    fn with_extra_roots(
        base: &str,
        trust: Trust,
        roots: &[CertificateDer<'static>],
    ) -> Result<Client, ClientError> {
        let mut client = Client::new(base, trust.clone())?;
        if client.tls.is_some() {
            client.tls = Some(Tls::new_with_roots(trust, roots)?);
        }
        Ok(client)
    }

    /// Sends `request` and returns once the response head is in.
    pub async fn send(&self, request: Request<'_>) -> Result<Reply, ClientError> {
        tokio::time::timeout(CONNECT_TIMEOUT, self.exchange(request))
            .await
            .map_err(|_| failed("the Server did not answer in time"))?
    }

    /// The stored Error list of a Database, which only the Admin may read;
    /// `None` when the Server has none. `bearer` is an API token.
    pub async fn error_list(
        &self,
        database: &str,
        bearer: Option<&str>,
    ) -> Result<Option<ErrorList>, ClientError> {
        let path = format!(
            "/api/v1/admin/databases/{}/errors",
            locate64_core::percent_encode_component(database)
        );
        let mut request = Request::new(Method::GET, path);
        request.bearer = bearer;
        let reply = self.send(request).await?;
        let status = reply.status;
        if status == 200 {
            let bytes = reply.bytes().await?;
            return locate64_core::read_error_list(&bytes)
                .map(Some)
                .map_err(failed);
        }
        let body = reply.error_body().await?;
        match body["code"].as_str() {
            Some("no_error_list") if status == 404 => Ok(None),
            Some(code) => Err(failed(format!("the Server answered {status} ({code})"))),
            None => Err(failed(format!("the Server answered {status}"))),
        }
    }

    async fn exchange(&self, request: Request<'_>) -> Result<Reply, ClientError> {
        let host = self.url.host_str().unwrap_or_default();
        let bare_host = host.trim_matches(['[', ']']);
        let port = self
            .url
            .port_or_known_default()
            .ok_or_else(|| failed("the URL has no known port"))?;
        let tcp = TcpStream::connect((bare_host, port))
            .await
            .map_err(|e| failed(format!("cannot connect to {host}:{port}: {e}")))?;
        let path = format!("{}{}", self.url.path().trim_end_matches('/'), request.path);
        let mut builder = HttpRequest::builder()
            .method(request.method)
            .uri(path)
            .header(
                hyper::header::HOST,
                self.url[url::Position::BeforeHost..url::Position::AfterPort].to_string(),
            )
            .header(
                hyper::header::ACCEPT,
                "application/json, application/x-ndjson",
            )
            .header(hyper::header::USER_AGENT, "locate64")
            .header(hyper::header::CONNECTION, "close");
        if let Some(token) = request.bearer {
            builder = builder.header(hyper::header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(cookie) = request.cookie {
            builder = builder
                .header(hyper::header::COOKIE, cookie)
                .header("x-locate64-csrf", "1");
        }
        for (name, value) in &request.headers {
            builder = builder.header(*name, value);
        }
        let body = match &request.json {
            Some(json) => {
                builder = builder.header(hyper::header::CONTENT_TYPE, "application/json");
                Full::new(Bytes::from(json.to_string()))
            }
            None => Full::new(Bytes::new()),
        };
        let http = builder.body(body).map_err(failed)?;
        match &self.tls {
            None => roundtrip(TokioIo::new(tcp), http).await,
            Some(tls) => {
                let name = ServerName::try_from(bare_host.to_string())
                    .map_err(|_| failed("the host is not a valid TLS name"))?;
                let stream =
                    tls.connector
                        .connect(name, tcp)
                        .await
                        .map_err(|e| match tls.explain(&e) {
                            ClientError::Failed(_) => failed(format!("TLS failed: {e}")),
                            refused => refused,
                        })?;
                roundtrip(TokioIo::new(stream), http).await
            }
        }
    }
}

impl Tls {
    /// The TLS client for `trust`, with the bundled web PKI roots.
    pub fn for_trust(trust: Trust) -> Result<Tls, ClientError> {
        Tls::new_with_roots(trust, &[])
    }

    /// A configuration for another HTTP stack to use. A certificate it refuses
    /// ends the handshake with an error that [`Tls::explain`] can read.
    pub fn client_config(&self) -> rustls::ClientConfig {
        (*self.config).clone()
    }

    /// `extra_roots` is a test seam (see `Client::with_extra_roots`);
    /// production passes `&[]`.
    fn new_with_roots(
        trust: Trust,
        extra_roots: &[CertificateDer<'static>],
    ) -> Result<Tls, ClientError> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        for root in extra_roots {
            roots.add(root.clone()).map_err(failed)?;
        }
        let web_pki =
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()
                .map_err(failed)?;
        let verifier = Verifier {
            provider: provider.clone(),
            trust: trust.clone(),
            roots: web_pki,
        };
        let config = Arc::new(
            rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(failed)?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(verifier))
                .with_no_client_auth(),
        );
        Ok(Tls {
            connector: TlsConnector::from(config.clone()),
            config,
            trust,
        })
    }

    /// The error for a failed request: a certificate the verifier refused is
    /// told apart from a connection that simply broke. `error` is the error of
    /// the HTTP stack or of the handshake; the refusal is looked up in its
    /// chain, so it belongs to that request alone.
    pub fn explain(&self, error: &(dyn std::error::Error + 'static)) -> ClientError {
        match (refusal(error), &self.trust) {
            (Some(r), Trust::Pinned(pin)) => ClientError::Changed {
                pinned: pin.clone(),
                presented: r.presented.clone(),
            },
            (Some(r), Trust::System) => ClientError::Untrusted {
                fingerprint: r.presented.clone(),
                reason: r.reason.clone(),
            },
            (None, _) => failed(error),
        }
    }
}

async fn roundtrip<T>(
    io: TokioIo<T>,
    request: HttpRequest<Full<Bytes>>,
) -> Result<Reply, ClientError>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| failed(format!("HTTP handshake failed: {e}")))?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let response = sender
        .send_request(request)
        .await
        .map_err(|e| failed(format!("request failed: {e}")))?;
    let set_cookies = response
        .headers()
        .get_all(hyper::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_string))
        .collect();
    let content_type = response
        .headers()
        .get(hyper::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let etag = response
        .headers()
        .get(hyper::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let retry_after = response
        .headers()
        .get(hyper::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    Ok(Reply {
        status: response.status().as_u16(),
        etag,
        retry_after,
        content_type,
        set_cookies,
        body: response.into_body(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::TlsAcceptor;

    /// A certificate authority, and a certificate for `localhost` issued by it.
    struct Pki {
        ca: CertificateDer<'static>,
        leaf: CertificateDer<'static>,
        leaf_key: rustls::pki_types::PrivateKeyDer<'static>,
    }

    fn pki() -> Pki {
        let ca_key = KeyPair::generate().unwrap();
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = ca_params.self_signed(&ca_key).unwrap();
        let issuer = Issuer::new(ca_params, ca_key);
        let leaf_key = KeyPair::generate().unwrap();
        let leaf = CertificateParams::new(vec!["localhost".to_string()])
            .unwrap()
            .signed_by(&leaf_key, &issuer)
            .unwrap();
        Pki {
            ca: ca.der().clone(),
            leaf: leaf.der().clone(),
            leaf_key: rustls::pki_types::PrivateKeyDer::try_from(leaf_key.serialize_der()).unwrap(),
        }
    }

    /// Serves `HTTP 200` over TLS with the certificate of `pki`; returns the port.
    fn serve(rt: &tokio::runtime::Runtime, pki: &Pki) -> u16 {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![pki.leaf.clone()], pki.leaf_key.clone_key())
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = rt
            .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        rt.spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut buf = [0u8; 1024];
                    let _ = tls.read(&mut buf).await;
                    let _ = tls
                        .write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = tls.shutdown().await;
                });
            }
        });
        port
    }

    fn healthz(rt: &tokio::runtime::Runtime, client: &Client) -> Result<u16, ClientError> {
        rt.block_on(client.send(Request::new(Method::GET, "/healthz")))
            .map(|reply| reply.status)
    }

    #[test]
    fn a_certificate_from_a_trusted_authority_needs_no_pin_and_any_other_is_reported() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let pki = pki();
        let port = serve(&rt, &pki);
        let url = format!("https://localhost:{port}");

        // the authority is trusted: no pin, nothing to confirm
        let client =
            Client::with_extra_roots(&url, Trust::System, std::slice::from_ref(&pki.ca)).unwrap();
        assert_eq!(healthz(&rt, &client).unwrap(), 200);

        // the same certificate without its authority is not trusted and is
        // reported with its fingerprint, to be pinned after confirmation
        let client = Client::new(&url, Trust::System).unwrap();
        match healthz(&rt, &client) {
            Err(ClientError::Untrusted { fingerprint, .. }) => {
                assert_eq!(fingerprint, Fingerprint::of_der(&pki.leaf));
                let pinned = Client::new(&url, Trust::Pinned(fingerprint)).unwrap();
                assert_eq!(healthz(&rt, &pinned).unwrap(), 200);
            }
            other => panic!(
                "expected an untrusted certificate, got {:?}",
                other.map(|_| ())
            ),
        }
    }

    #[test]
    fn the_key_exchange_is_post_quantum() {
        let rt = runtime();
        let pki = pki();
        let port = serve(&rt, &pki);
        let tls = Tls::new_with_roots(Trust::System, std::slice::from_ref(&pki.ca)).unwrap();
        let group = rt.block_on(async {
            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let name = ServerName::try_from("localhost").unwrap();
            let stream = tls.connector.connect(name, tcp).await.unwrap();
            let group = stream.get_ref().1.negotiated_key_exchange_group();
            group.unwrap().name()
        });
        assert_eq!(group, rustls::NamedGroup::X25519MLKEM768);
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn two_servers_on_one_host_each_report_their_own_certificate() {
        let rt = runtime();
        let (a, b) = (pki(), pki());
        let urls = [
            format!("https://localhost:{}", serve(&rt, &a)),
            format!("https://localhost:{}", serve(&rt, &b)),
        ];
        let expected = [Fingerprint::of_der(&a.leaf), Fingerprint::of_der(&b.leaf)];
        let clients = urls
            .iter()
            .map(|url| Client::new(url, Trust::System).unwrap())
            .collect::<Vec<_>>();
        std::thread::scope(|s| {
            for ((url, client), expected) in urls.iter().zip(&clients).zip(&expected) {
                for _ in 0..4 {
                    let rt = &rt;
                    s.spawn(move || {
                        for _ in 0..10 {
                            match healthz(rt, client) {
                                Err(ClientError::Untrusted { fingerprint, .. }) => {
                                    assert_eq!(&fingerprint, expected, "{url}")
                                }
                                other => panic!("{url}: {other:?}"),
                            }
                        }
                    });
                }
            }
        });
    }

    #[test]
    fn concurrent_refused_requests_to_one_server_all_see_its_fingerprint() {
        let rt = runtime();
        let server = pki();
        let url = format!("https://localhost:{}", serve(&rt, &server));
        let expected = Fingerprint::of_der(&server.leaf);
        // one client shared by every request, as the GUI's transport does
        let client = Client::new(&url, Trust::System).unwrap();
        let wrong_pin = Client::new(&url, Trust::Pinned(Fingerprint::of_der(&pki().leaf))).unwrap();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..10 {
                        match healthz(&rt, &client) {
                            Err(ClientError::Untrusted { fingerprint, .. }) => {
                                assert_eq!(fingerprint, expected)
                            }
                            other => panic!("{other:?}"),
                        }
                        match healthz(&rt, &wrong_pin) {
                            Err(ClientError::Changed { presented, .. }) => {
                                assert_eq!(presented, expected)
                            }
                            other => panic!("{other:?}"),
                        }
                    }
                });
            }
        });
    }
}
