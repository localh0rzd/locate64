//! `locate64 serve`: runs the Server until it is killed.
use crate::Failure;
use crate::cli::{Cli, ServeArgs};
use locate64_server::{Server, ServerOptions, SettingSource, Tls};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;

/// The Server's settings from `--config` (seed file), the `LOCATE64_*`
/// environment and `--data-dir`; shared with `healthcheck`.
pub fn server_options(cli: &Cli) -> Result<ServerOptions, Failure> {
    server_options_from(cli.config.as_deref(), cli.data_dir.clone())
}

/// `server_options` from the two flags it reads.
pub fn server_options_from(
    config: Option<&Path>,
    data_dir: Option<std::path::PathBuf>,
) -> Result<ServerOptions, Failure> {
    let seed = match config {
        Some(path) => Some((
            path,
            std::fs::read_to_string(path)
                .map_err(|e| Failure(format!("cannot read seed file {}: {e}", path.display())))?,
        )),
        None => None,
    };
    Ok(ServerOptions::resolve_from(
        seed.as_ref().map(|(path, text)| (*path, text.as_str())),
        &|k| std::env::var(k).ok(),
        data_dir.map(|d| (d, SettingSource::Flag("--data-dir".to_string()))),
    )?)
}

/// What `serve` runs with: the settings of `server_options_from`, and plain HTTP
/// when `insecure_http` is set.
pub fn options_for_serving(
    config: Option<&Path>,
    data_dir: Option<std::path::PathBuf>,
    insecure_http: bool,
) -> Result<ServerOptions, Failure> {
    let mut options = server_options_from(config, data_dir)?;
    if insecure_http {
        options.tls = Tls::Off;
        options.sources.tls = SettingSource::Flag("--insecure-http".to_string());
        options
            .sources
            .add_flag_layer("tls", "--insecure-http", "off");
    }
    Ok(options)
}

/// `http` for plain HTTP, else `https`.
pub fn scheme(tls: &Tls) -> &'static str {
    if *tls == Tls::Off { "http" } else { "https" }
}

/// Where a browser or `healthcheck` reaches the Server these options describe:
/// scheme, its own address (a wildcard `bind` becomes loopback), port and base
/// path, without a trailing slash.
pub fn server_url(options: &ServerOptions) -> String {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    let ip = match options.bind.ip() {
        ip if ip.is_unspecified() && ip.is_ipv6() => IpAddr::from(Ipv6Addr::LOCALHOST),
        ip if ip.is_unspecified() => IpAddr::from(Ipv4Addr::LOCALHOST),
        ip => ip,
    };
    format!(
        "{}://{}{}",
        scheme(&options.tls),
        SocketAddr::new(ip, options.bind.port()),
        options.base_path.as_str()
    )
}

pub fn run(cli: &Cli, args: &ServeArgs) -> Result<u8, Failure> {
    if args.windows_service {
        #[cfg(windows)]
        return crate::service_windows::run_as_service(cli, args);
        #[cfg(not(windows))]
        return Err(Failure(
            "`serve --windows-service` is only available on Windows".into(),
        ));
    }
    let mut options = options_for_serving(
        cli.config.as_deref(),
        cli.data_dir.clone(),
        args.insecure_http,
    )?;
    crate::logging::note_flags(&mut options.sources, cli.verbosity());
    crate::logging::init(cli.verbosity(), options.log_level.as_deref())?;
    // Before any thread, Root or socket exists.
    crate::privdrop::drop_if_requested(&options.data_dir)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    // The stop sources are built inside the runtime: registering SIGTERM needs a reactor.
    let result = runtime.block_on(async { serve(options, default_stop_sources(), |_| {}).await });
    // Dropping the runtime would wait for blocking work, such as an Update
    // that outlived the shutdown grace. Indexes are replaced atomically, so
    // leaving that work behind at exit is safe.
    runtime.shutdown_timeout(std::time::Duration::ZERO);
    result
}

/// A way to ask `serve` to stop: resolves when a stop is requested.
pub type StopSource = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Runs the Server until any of `stops` resolves, then shuts it down
/// gracefully. Its events go to the `tracing` subscriber of the caller.
/// `on_started` is called with the bound address once `Server::start` has
/// succeeded (before the wait).
/// An empty `stops` stops at once; a source that panics counts as a stop.
pub async fn serve(
    options: ServerOptions,
    stops: Vec<StopSource>,
    on_started: impl FnOnce(std::net::SocketAddr),
) -> Result<u8, Failure> {
    let scheme = scheme(&options.tls);
    let server = Server::start(options).await?;
    on_started(server.addr());
    tracing::info!("locate64 server listening on {scheme}://{}", server.addr());
    wait_for_stop(stops).await;
    tracing::info!("locate64 server shutting down");
    server.shutdown().await;
    Ok(0)
}

/// Returns when the first of `sources` resolves.
async fn wait_for_stop(sources: Vec<StopSource>) {
    let mut set = tokio::task::JoinSet::new();
    for source in sources {
        set.spawn(source);
    }
    let _ = set.join_next().await;
}

/// Ctrl-C everywhere, plus SIGTERM on Unix (what `docker stop` and systemd send).
/// Must be called inside a Tokio runtime: registering SIGTERM needs its reactor.
pub fn default_stop_sources() -> Vec<StopSource> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut sources: Vec<StopSource> = vec![Box::pin(async {
        let _ = tokio::signal::ctrl_c().await;
    })];
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            sources.push(Box::pin(async move {
                term.recv().await;
            }));
        }
    }
    sources
}

#[cfg(test)]
mod tests {
    use super::*;
    use locate64_server::Seed;
    use tracing::instrument::WithSubscriber;

    fn options(dir: &Path) -> ServerOptions {
        ServerOptions::new(dir.to_path_buf(), Seed::default())
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn an_injected_source_stops_serve_gracefully() {
        let dir = tempfile::TempDir::new().unwrap();
        let buffer = crate::logging::capture::Buffer::default();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let never: StopSource = Box::pin(std::future::pending());
        let injected: StopSource = Box::pin(async move {
            let _ = stopped.await;
        });
        let code = tracing::subscriber::with_default(buffer.subscriber(), || {
            runtime().block_on(async {
                let (started_tx, started) = tokio::sync::oneshot::channel();
                let task = tokio::spawn(WithSubscriber::with_current_subscriber(serve(
                    options(dir.path()),
                    vec![never, injected],
                    move |addr| {
                        let _ = started_tx.send(addr);
                    },
                )));
                tokio::time::timeout(std::time::Duration::from_secs(10), started)
                    .await
                    .expect("serve did not start")
                    .unwrap();
                assert!(!task.is_finished(), "serve stopped without a request");
                stop.send(()).unwrap();
                tokio::time::timeout(std::time::Duration::from_secs(10), task)
                    .await
                    .expect("serve did not stop")
                    .unwrap()
            })
        });
        assert_eq!(code.map_err(|e| e.0).unwrap(), 0);
        let text = buffer.text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines.last().unwrap(),
            &"locate64 server shutting down",
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("locate64 server listening on http://")),
            "{lines:?}"
        );
    }

    #[test]
    fn the_log_can_point_at_a_file_with_the_setup_token_in_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let log_path = dir.path().join("serve.log");
        let file = crate::logging::subscriber(
            crate::logging::filter(Default::default(), None)
                .map_err(|f| f.0)
                .unwrap(),
            false,
            crate::logging::FileLog(log_path.clone()),
        );
        let ready: StopSource = Box::pin(async {});
        let code = tracing::subscriber::with_default(file, || {
            runtime().block_on(serve(
                options(&dir.path().join("data")),
                vec![ready],
                |_| {},
            ))
        })
        .map_err(|e| e.0)
        .unwrap();
        assert_eq!(code, 0);
        let text = std::fs::read_to_string(&log_path).unwrap();
        assert!(text.contains("Admin setup token (one-time): "), "{text}");
        assert!(text.contains("locate64 server listening on"), "{text}");
        assert!(text.contains("locate64 server shutting down"), "{text}");
    }

    #[test]
    fn insecure_http_is_the_last_layer_of_the_tls_line() {
        let dir = tempfile::tempdir().unwrap();
        let options = options_for_serving(None, Some(dir.path().to_path_buf()), true)
            .map_err(|e| e.0)
            .unwrap();
        let line = options
            .sources
            .layers
            .iter()
            .find(|l| l.key == "tls")
            .unwrap();
        assert_eq!(
            line.to_string(),
            "tls: default self-signed, seed file unset, LOCATE64_TLS unset, --insecure-http → off"
        );
    }
}
