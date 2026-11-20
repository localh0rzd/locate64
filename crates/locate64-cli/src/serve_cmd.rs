//! `locate64 serve`: runs the Server until it is killed.
use crate::Failure;
use crate::cli::{Cli, ServeArgs};
use locate64_server::{Server, ServerOptions, Tls};

pub fn run(cli: &Cli, args: &ServeArgs) -> Result<u8, Failure> {
    let seed_text = match &cli.config {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .map_err(|e| Failure(format!("cannot read seed file {}: {e}", path.display())))?,
        ),
        None => None,
    };
    let mut options = ServerOptions::resolve_with_data_dir(
        seed_text.as_deref(),
        &|k| std::env::var(k).ok(),
        cli.data_dir.clone(),
    )?;
    if args.insecure_http {
        options.tls = Tls::Off;
    }
    let scheme = if options.tls == Tls::Off {
        "http"
    } else {
        "https"
    };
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
