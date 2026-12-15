//! TLS certificates: configured files, or a self-signed one generated on
//! first run and kept in the data directory.
use crate::{StartError, Tls};
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::pki_types::pem::{self, PemObject};
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::{ServerConfig, crypto::ring};

const GENERATED_CERT: &str = "tls-cert.pem";
const GENERATED_KEY: &str = "tls-key.pem";

/// A TLS setting that cannot be used.
fn fail(what: String) -> StartError {
    StartError::Seed {
        entity: "tls".into(),
        problem: what,
    }
}

/// The acceptor for `tls`, or `None` for plain HTTP. Logs the certificate's
/// fingerprint.
pub fn acceptor(tls: &Tls, data_dir: &Path) -> Result<Option<TlsAcceptor>, StartError> {
    let (cert_path, key_path) = match tls {
        Tls::Off => return Ok(None),
        Tls::Files { cert, key } => (cert.clone(), key.clone()),
        Tls::SelfSigned => {
            let (cert, key) = (data_dir.join(GENERATED_CERT), data_dir.join(GENERATED_KEY));
            // The key is written first and the certificate last, so a key
            // without a certificate is an interrupted generation: redo it.
            match (cert.exists(), key.exists()) {
                (true, true) => {}
                (false, _) => generate(&cert, &key)?,
                (true, false) => {
                    return Err(fail(format!(
                        "{} exists without its key {}; remove it to generate a new certificate",
                        cert.display(),
                        key.display()
                    )));
                }
            }
            (cert, key)
        }
    };
    let certs = read_certs(&cert_path)?;
    let key = read_key(&key_path)?;
    tracing::info!(
        "TLS certificate SHA-256 fingerprint: {}",
        locate64_core::Fingerprint::of_der(&certs[0])
    );
    // ring has no post-quantum key exchange (deprecated in rustls 0.23.48); kept until the
    // crypto provider is chosen again.
    #[allow(deprecated)]
    let provider = Arc::new(ring::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| fail(format!("TLS setup: {e}")))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| {
            fail(format!(
                "the certificate {} does not match the key {}: {e}",
                cert_path.display(),
                key_path.display()
            ))
        })?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Some(TlsAcceptor::from(Arc::new(config))))
}

fn generate(cert: &Path, key: &Path) -> Result<(), StartError> {
    let generated = rcgen::generate_simple_self_signed(vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ])
    .map_err(|e| fail(format!("cannot generate a certificate: {e}")))?;
    write_key(key, generated.signing_key.serialize_pem().as_bytes())?;
    write_certificate(cert, generated.cert.pem().as_bytes())?;
    sync_dir(cert.parent().unwrap_or(Path::new(".")))
}

fn write_key(path: &Path, bytes: &[u8]) -> Result<(), StartError> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    replace_file(path, bytes, options)
}

fn write_certificate(path: &Path, bytes: &[u8]) -> Result<(), StartError> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    replace_file(path, bytes, options)
}

/// Writes `bytes` to a temporary file opened with `options` and renames it
/// over `path`.
fn replace_file(
    path: &Path,
    bytes: &[u8],
    options: std::fs::OpenOptions,
) -> Result<(), StartError> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Makes the renames in `dir` durable. Directories cannot be opened for
/// syncing everywhere, so this is best effort off unix.
fn sync_dir(dir: &Path) -> Result<(), StartError> {
    match std::fs::File::open(dir).and_then(|d| d.sync_all()) {
        Err(e) if cfg!(unix) => Err(e.into()),
        _ => Ok(()),
    }
}

fn read_certs(path: &Path) -> Result<Vec<CertificateDer<'static>>, StartError> {
    let file = std::fs::File::open(path)
        .map_err(|e| fail(format!("cannot read certificate {}: {e}", path.display())))?;
    let certs: Vec<_> = CertificateDer::pem_reader_iter(BufReader::new(file))
        .collect::<Result<_, _>>()
        .map_err(|e| fail(format!("bad certificate file {}: {e}", path.display())))?;
    if certs.is_empty() {
        return Err(fail(format!("no certificate in {}", path.display())));
    }
    Ok(certs)
}

fn read_key(path: &Path) -> Result<PrivateKeyDer<'static>, StartError> {
    let file = std::fs::File::open(path)
        .map_err(|e| fail(format!("cannot read key {}: {e}", path.display())))?;
    PrivateKeyDer::from_pem_reader(BufReader::new(file)).map_err(|e| match e {
        pem::Error::NoItemsFound => fail(format!("no private key in {}", path.display())),
        e => fail(format!("bad key file {}: {e}", path.display())),
    })
}
