//! `locate64 healthcheck`: asks a running Server's `/healthz` whether it is
//! up, for container health checks (the image has no curl). Exit 0 = healthy,
//! 1 = not.
use crate::Failure;
use crate::cli::{Cli, HealthcheckArgs};
use crate::serve_cmd::{server_options, server_url};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// How long one check waits for the connection and for the reply.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(5);

pub fn run(cli: &Cli, args: &HealthcheckArgs) -> Result<u8, Failure> {
    // every failure, bad settings included, is "unhealthy" (exit 1)
    let outcome = (|| {
        let url = match &args.url {
            Some(url) => url.clone(),
            None => default_url(cli).map_err(|e| e.0)?,
        };
        probe(&url, TIMEOUT)
    })();
    match outcome {
        Ok(()) => Ok(0),
        Err(e) => {
            eprintln!("unhealthy: {e}");
            Ok(1)
        }
    }
}

/// `/healthz` of the Server these settings describe: its scheme from the TLS
/// setting, its own address from `bind` and its base path.
fn default_url(cli: &Cli) -> Result<String, Failure> {
    Ok(format!("{}/healthz", server_url(&server_options(cli)?)))
}

/// One health check of `url` (a full `/healthz` URL): the certificate is not
/// verified, a 200 reply is healthy. Shared with `service install`, which
/// waits for the Service with it.
pub(crate) fn probe(url: &str, timeout: Duration) -> Result<(), String> {
    check(&HealthUrl::parse(url)?, timeout).map_err(|e| format!("{url}: {e}"))
}

/// A parsed `http://` or `https://` URL.
struct HealthUrl {
    tls: bool,
    /// Without IPv6 brackets.
    host: String,
    port: u16,
    /// `host[:port]` as written, for the Host header.
    authority: String,
    path: String,
}

impl HealthUrl {
    fn parse(url: &str) -> Result<HealthUrl, String> {
        let (tls, rest) = if let Some(r) = url.strip_prefix("http://") {
            (false, r)
        } else if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else {
            return Err(format!(
                "`{url}`: the URL must start with http:// or https://"
            ));
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let default_port = if tls { 443 } else { 80 };
        let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
            // [v6] or [v6]:port
            let (host, after) = inner
                .split_once(']')
                .ok_or_else(|| format!("`{url}`: unclosed `[` in the host"))?;
            let port = match after.strip_prefix(':') {
                Some(p) => p.parse().map_err(|_| format!("`{url}`: bad port `{p}`"))?,
                None if after.is_empty() => default_port,
                None => return Err(format!("`{url}`: unexpected text after the host")),
            };
            (host, port)
        } else {
            match authority.split_once(':') {
                Some((h, p)) => (
                    h,
                    p.parse().map_err(|_| format!("`{url}`: bad port `{p}`"))?,
                ),
                None => (authority, default_port),
            }
        };
        if host.is_empty() {
            return Err(format!("`{url}`: the URL has no host"));
        }
        Ok(HealthUrl {
            tls,
            host: host.to_string(),
            port,
            authority: authority.to_string(),
            path: path.to_string(),
        })
    }
}

/// One GET; healthy means a 200 reply.
fn check(url: &HealthUrl, timeout: Duration) -> Result<(), String> {
    let addr = (url.host.as_str(), url.port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("no address")?;
    let tcp = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(timeout)).ok();
    tcp.set_write_timeout(Some(timeout)).ok();
    let head = if url.tls {
        // ring has no post-quantum key exchange (deprecated in rustls 0.23.48); kept until the
        // crypto provider is chosen again.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
            .with_no_client_auth();
        let name = ServerName::try_from(url.host.clone()).map_err(|e| e.to_string())?;
        let conn =
            rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
        get(&mut rustls::StreamOwned::new(conn, tcp), url)?
    } else {
        get(&mut { tcp }, url)?
    };
    let status = head.lines().next().unwrap_or("");
    if status.split_whitespace().nth(1) == Some("200") {
        Ok(())
    } else {
        Err(format!("unexpected reply `{status}`"))
    }
}

/// Sends the request and returns what was read of the reply head.
fn get(stream: &mut (impl Read + Write), url: &HealthUrl) -> Result<String, String> {
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        url.path, url.authority
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = Vec::new();
    read_head(stream, &mut reply)?;
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

/// Reads until the status line is in; a TLS peer that closes without a
/// close_notify still leaves us with what it sent.
fn read_head(stream: &mut impl Read, out: &mut Vec<u8>) -> Result<(), String> {
    let mut buf = [0u8; 512];
    while !out.contains(&b'\n') {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if !out.is_empty() && e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// The check is against the local Server and its self-signed certificate,
/// so the certificate is not verified; liveness is the question, not identity.
#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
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
            &self.0.signature_verification_algorithms,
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
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    #[test]
    fn a_server_that_accepts_and_never_replies_fails_within_the_budget() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/healthz", listener.local_addr().unwrap());
        // the backlog accepts the connection; nobody reads or replies
        let started = Instant::now();
        let err = probe(&url, Duration::from_millis(200)).unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert!(err.starts_with(&url), "{err}");
        drop(listener);
    }
}
