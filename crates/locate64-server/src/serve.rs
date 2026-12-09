//! The accept loop: plain HTTP or TLS, HTTP/1.1 and (under TLS) HTTP/2, and
//! graceful shutdown.
use axum::Router;
use axum::extract::ConnectInfo;
use hyper_util::rt::TokioIo;
use hyper_util::server::conn::auto;
use hyper_util::service::TowerToHyperService;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;

/// A client has this long to finish the TLS handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Serves `app` on `listener` until `shutdown` changes. Connections are then
/// asked to finish. The caller decides how long to wait and then drops this
/// future, which drops the connections still open and so cancels whatever
/// their requests were doing.
pub async fn run(
    listener: TcpListener,
    acceptor: Option<TlsAcceptor>,
    app: Router,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    let app = app.clone().layer(axum::Extension(ConnectInfo(peer)));
                    let acceptor = acceptor.clone();
                    let shutdown = shutdown.clone();
                    crate::task::spawn_in(&mut connections, async move {
                        match acceptor {
                            None => {
                                serve_connection(stream, app, shutdown, Protocols::Http1Only).await
                            }
                            Some(acceptor) => {
                                let handshake =
                                    tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream));
                                if let Ok(Ok(tls)) = handshake.await {
                                    serve_connection(tls, app, shutdown, Protocols::Negotiated).await;
                                }
                            }
                        }
                    });
                }
                // e.g. out of file descriptors: back off instead of spinning
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    drop(listener);
    while connections.join_next().await.is_some() {}
}

/// Which HTTP versions a connection may speak.
#[derive(Clone, Copy)]
enum Protocols {
    /// Plain HTTP: HTTP/1.1 only (no h2c).
    Http1Only,
    /// Under TLS: whatever ALPN agreed, HTTP/2 or HTTP/1.1.
    Negotiated,
}

async fn serve_connection<I>(
    io: I,
    app: Router,
    mut shutdown: watch::Receiver<bool>,
    protocols: Protocols,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(io);
    let service = TowerToHyperService::new(app);
    match protocols {
        Protocols::Http1Only => {
            // (the auto builder ignores `http1_only` when upgrades are on)
            let connection = hyper::server::conn::http1::Builder::new()
                .serve_connection(io, service)
                .with_upgrades();
            tokio::pin!(connection);
            tokio::select! {
                _ = connection.as_mut() => {}
                _ = shutdown.changed() => {
                    connection.as_mut().graceful_shutdown();
                    let _ = connection.await;
                }
            }
        }
        Protocols::Negotiated => {
            let builder = auto::Builder::new(crate::task::Executor);
            let connection = builder.serve_connection_with_upgrades(io, service);
            tokio::pin!(connection);
            tokio::select! {
                _ = connection.as_mut() => {}
                _ = shutdown.changed() => {
                    connection.as_mut().graceful_shutdown();
                    let _ = connection.await;
                }
            }
        }
    }
}
