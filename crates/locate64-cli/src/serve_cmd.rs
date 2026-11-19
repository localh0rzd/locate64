//! `locate64 serve`: runs the Server until it is killed.
use crate::Failure;
use crate::cli::Cli;
use locate64_server::{Server, ServerOptions};

pub fn run(cli: &Cli) -> Result<u8, Failure> {
    let seed_text = match &cli.config {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .map_err(|e| Failure(format!("cannot read seed file {}: {e}", path.display())))?,
        ),
        None => None,
    };
    let options = ServerOptions::resolve_with_data_dir(
        seed_text.as_deref(),
        &|k| std::env::var(k).ok(),
        cli.data_dir.clone(),
    )?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let server = Server::start(options).await?;
        eprintln!("locate64 server listening on http://{}", server.addr());
        std::future::pending::<()>().await;
        drop(server);
        Ok(0)
    })
}
