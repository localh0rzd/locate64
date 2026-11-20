//! `locate64 serve`: runs the Server until it is killed.
use crate::Failure;
use crate::cli::{Cli, ServeArgs};
use locate64_server::{Server, ServerOptions, Tls};

/// The Server's settings from `--config` (seed file), the `LOCATE64_*`
/// environment and `--data-dir`; shared with `healthcheck`.
pub fn server_options(cli: &Cli) -> Result<ServerOptions, Failure> {
    let seed_text = match &cli.config {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .map_err(|e| Failure(format!("cannot read seed file {}: {e}", path.display())))?,
        ),
        None => None,
    };
    Ok(ServerOptions::resolve_with_data_dir(
        seed_text.as_deref(),
        &|k| std::env::var(k).ok(),
        cli.data_dir.clone(),
    )?)
}

/// `http` for plain HTTP, else `https`.
pub fn scheme(tls: &Tls) -> &'static str {
    if *tls == Tls::Off { "http" } else { "https" }
}

pub fn run(cli: &Cli, args: &ServeArgs) -> Result<u8, Failure> {
    let mut options = server_options(cli)?;
    if args.insecure_http {
        options.tls = Tls::Off;
    }
    let scheme = scheme(&options.tls);
    // Before any thread, Root or socket exists.
    crate::privdrop::drop_if_requested(&options.data_dir)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        let server = Server::start(options).await?;
        eprintln!("locate64 server listening on {scheme}://{}", server.addr());
        wait_for_stop_signal().await;
        eprintln!("locate64 server shutting down");
        server.shutdown().await;
        Ok(0)
    });
    // Dropping the runtime would wait for blocking work, such as an Update
    // that outlived the shutdown grace. Indexes are replaced atomically, so
    // leaving that work behind at exit is safe.
    runtime.shutdown_timeout(std::time::Duration::ZERO);
    result
}

/// Returns on Ctrl-C or (unix) SIGTERM, which is what `docker stop` sends.
async fn wait_for_stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
