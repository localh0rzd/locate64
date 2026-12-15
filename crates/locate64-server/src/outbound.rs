//! A small HTTP(S) client for the Server's own requests to an OIDC provider.
//!
//! It uses rustls with the `ring` provider and bundled web PKI roots, so the
//! static musl image needs neither OpenSSL nor a CA bundle. Every request is
//! bounded in time and in response size, and redirects are never followed.
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::pki_types::{CertificateDer, pem::PemObject};
use tokio_rustls::rustls::{ClientConfig, RootCertStore, crypto::ring};
use url::Url;

/// How long one request may take in all, connecting included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest response body accepted.
const MAX_BODY: usize = 1024 * 1024;

pub struct Response {
    pub status: u16,
    pub body: Bytes,
}

pub struct Outbound {
    tls: TlsConnector,
}

impl Outbound {
    /// Trusts the bundled web PKI roots and, besides them, the
    /// certificates in the PEM file `ca_file` (a private CA, or a
    /// provider's own self-signed certificate).
    pub fn new(ca_file: Option<&std::path::Path>) -> Result<Outbound, String> {
        let mut roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        if let Some(path) = ca_file {
            let file = std::fs::File::open(path)
                .map_err(|e| format!("cannot read the CA file {}: {e}", path.display()))?;
            let certs: Vec<_> = CertificateDer::pem_reader_iter(std::io::BufReader::new(file))
                .collect::<Result<_, _>>()
                .map_err(|e| format!("the CA file {} is not PEM: {e}", path.display()))?;
            if certs.is_empty() {
                return Err(format!(
                    "the CA file {} holds no certificate",
                    path.display()
                ));
            }
            for cert in certs {
                roots
                    .add(cert)
                    .map_err(|e| format!("a certificate in {} is unusable: {e}", path.display()))?;
            }
        }
        // ring has no post-quantum key exchange (deprecated in rustls 0.23.48); kept until the
        // crypto provider is chosen again.
        #[allow(deprecated)]
        let provider = Arc::new(ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("the ring provider supports the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Outbound {
            tls: TlsConnector::from(Arc::new(config)),
        })
    }

    /// `GET url`.
    pub async fn get(&self, url: &Url) -> Result<Response, String> {
        self.send(Method::GET, url, &[], None).await
    }

    /// `POST url` with a form-encoded body.
    pub async fn post_form(
        &self,
        url: &Url,
        headers: &[(&str, String)],
        form: &[(&str, &str)],
    ) -> Result<Response, String> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        self.send(Method::POST, url, headers, Some(body)).await
    }

    async fn send(
        &self,
        method: Method,
        url: &Url,
        headers: &[(&str, String)],
        form_body: Option<String>,
    ) -> Result<Response, String> {
        tokio::time::timeout(
            REQUEST_TIMEOUT,
            self.exchange(method, url, headers, form_body),
        )
        .await
        .map_err(|_| "the request timed out".to_string())?
    }

    async fn exchange(
        &self,
        method: Method,
        url: &Url,
        headers: &[(&str, String)],
        form_body: Option<String>,
    ) -> Result<Response, String> {
        let host = url.host_str().ok_or("the URL has no host")?;
        let port = url
            .port_or_known_default()
            .ok_or("the URL has no known port")?;
        let tcp = TcpStream::connect((host.trim_matches(['[', ']']), port))
            .await
            .map_err(|e| format!("cannot connect: {e}"))?;
        let mut request = Request::builder()
            .method(method)
            .uri(&url[url::Position::BeforePath..url::Position::AfterQuery])
            .header(
                hyper::header::HOST,
                url[url::Position::BeforeHost..url::Position::AfterPort].to_string(),
            )
            .header(hyper::header::ACCEPT, "application/json")
            .header(hyper::header::USER_AGENT, "locate64")
            .header(hyper::header::CONNECTION, "close");
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let body = match form_body {
            Some(form) => {
                request = request.header(
                    hyper::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                );
                Full::new(Bytes::from(form))
            }
            None => Full::new(Bytes::new()),
        };
        let request = request.body(body).map_err(|e| e.to_string())?;
        match url.scheme() {
            "https" => {
                let name = ServerName::try_from(host.trim_matches(['[', ']']).to_string())
                    .map_err(|_| "the host is not a valid TLS name".to_string())?;
                let tls = self
                    .tls
                    .connect(name, tcp)
                    .await
                    .map_err(|e| format!("TLS failed: {e}"))?;
                roundtrip(TokioIo::new(tls), request).await
            }
            "http" => roundtrip(TokioIo::new(tcp), request).await,
            other => Err(format!("`{other}` is not http or https")),
        }
    }
}

async fn roundtrip<T>(io: TokioIo<T>, request: Request<Full<Bytes>>) -> Result<Response, String>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("HTTP handshake failed: {e}"))?;
    crate::task::spawn(async move {
        let _ = connection.await;
    });
    let response = sender
        .send_request(request)
        .await
        .map_err(|e| format!("request failed: {e}"))?;
    let status = response.status().as_u16();
    let body = Limited::new(response.into_body(), MAX_BODY)
        .collect()
        .await
        .map_err(|_| "the response is too large or broken".to_string())?
        .to_bytes();
    Ok(Response { status, body })
}
