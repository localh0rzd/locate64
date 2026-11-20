//! A small HTTP(S) client for a Server's `/api/v1`, with certificate pinning.
//!
//! TLS is rustls with the `ring` provider and the bundled web PKI roots, so
//! the static musl image needs neither OpenSSL nor a CA bundle. A Server
//! with a self-signed certificate is trusted only by its pinned SHA-256
//! fingerprint ([`Trust::Pinned`]); a certificate that is neither trusted
//! nor pinned is reported with its fingerprint ([`ClientError::Untrusted`]) so
//! that the caller can ask the user before pinning it.
//!
//! Redirects are not followed, and secrets never appear in an error message.
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request as HttpRequest};
use hyper_util::rt::TokioIo;
use locate64_core::Fingerprint;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, RootCertStore, SignatureScheme};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use url::Url;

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

/// Remembers the fingerprint of a certificate the verifier turned down.
type Rejected = Arc<Mutex<Option<(Fingerprint, String)>>>;

#[derive(Debug)]
struct Verifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
    trust: Trust,
    roots: Arc<WebPkiServerVerifier>,
    rejected: Rejected,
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
        if let Err(e @ rustls::Error::InvalidCertificate(_)) = &verdict {
            *self.rejected.lock().unwrap() = Some((presented, e.to_string()));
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
}

impl<'a> Request<'a> {
    pub fn new(method: Method, path: impl Into<String>) -> Request<'a> {
        Request {
            method,
            path: path.into(),
            bearer: None,
            cookie: None,
            json: None,
        }
    }
}

/// A response whose head has arrived.
pub struct Reply {
    pub status: u16,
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

struct Tls {
    connector: TlsConnector,
    trust: Trust,
    rejected: Rejected,
}

impl Client {
    /// A client for the Server at `base` (`http://` or `https://`, maybe with
    /// a base path). `trust` matters for `https` only.
    pub fn new(base: &str, trust: Trust) -> Result<Client, ClientError> {
        let url = Url::parse(base).map_err(|e| failed(format!("`{base}`: {e}")))?;
        let tls = match url.scheme() {
            "http" => None,
            "https" => Some(Tls::new(trust)?),
            other => return Err(failed(format!("`{other}` is not http or https"))),
        };
        if url.host_str().is_none() {
            return Err(failed(format!("`{base}` has no host")));
        }
        Ok(Client { url, tls })
    }

    /// Sends `request` and returns once the response head is in.
    pub async fn send(&self, request: Request<'_>) -> Result<Reply, ClientError> {
        tokio::time::timeout(CONNECT_TIMEOUT, self.exchange(request))
            .await
            .map_err(|_| failed("the Server did not answer in time"))?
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
                let stream = tls
                    .connector
                    .connect(name, tcp)
                    .await
                    .map_err(|e| tls.explain(e))?;
                roundtrip(TokioIo::new(stream), http).await
            }
        }
    }
}

impl Tls {
    fn new(trust: Trust) -> Result<Tls, ClientError> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let web_pki =
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()
                .map_err(failed)?;
        let rejected = Rejected::default();
        let verifier = Verifier {
            provider: provider.clone(),
            trust: trust.clone(),
            roots: web_pki,
            rejected: rejected.clone(),
        };
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(failed)?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        Ok(Tls {
            connector: TlsConnector::from(Arc::new(config)),
            trust,
            rejected,
        })
    }

    /// The error for a failed handshake: a refused certificate is told
    /// apart from a connection that simply broke.
    fn explain(&self, e: std::io::Error) -> ClientError {
        match (self.rejected.lock().unwrap().take(), &self.trust) {
            (Some((presented, _)), Trust::Pinned(pin)) => ClientError::Changed {
                pinned: pin.clone(),
                presented,
            },
            (Some((fingerprint, reason)), Trust::System) => ClientError::Untrusted {
                fingerprint,
                reason,
            },
            (None, _) => failed(format!("TLS failed: {e}")),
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
    Ok(Reply {
        status: response.status().as_u16(),
        content_type,
        set_cookies,
        body: response.into_body(),
    })
}
