//! The startup summary (ADR-0015): one info line per resolved setting, each
//! naming where its value came from. A secret is never printed, only whether
//! it is set.
use crate::{ServerOptions, Tls};

/// The settings: where the Server runs and how it is reached.
/// Logged before anything that can fail on them.
pub(crate) fn log_settings(options: &ServerOptions) {
    let sources = &options.sources;
    for line in &sources.layers {
        tracing::debug!("{line}");
    }
    tracing::info!(
        "Server data directory: {}{}",
        options.data_dir.display(),
        sources.data_dir.suffix()
    );
    match &sources.seed_file {
        Some(path) => tracing::info!("Seed file: {}", path.display()),
        None => tracing::info!("Seed file: none"),
    }
    tracing::info!(
        "Listening address: {}{}",
        options.bind,
        sources.bind.suffix()
    );
    if options.tunnel.enabled() {
        tracing::info!(
            "Tunnel: token set{}, tunnel port {}{}",
            sources.tunnel_token.suffix(),
            options.tunnel.bind,
            sources.tunnel_bind.suffix()
        );
    } else {
        tracing::info!(
            "Tunnel: token unset{}, no tunnel port",
            sources.tunnel_token.suffix()
        );
    }
    let base_path = match options.base_path.as_str() {
        "" => "none",
        path => path,
    };
    tracing::info!("Base path: {base_path}{}", sources.base_path.suffix());
    match &options.tls {
        Tls::Off => tracing::info!("TLS: off{}", sources.tls.suffix()),
        Tls::SelfSigned => tracing::info!("TLS: self-signed{}", sources.tls.suffix()),
        Tls::Files { cert, key } => tracing::info!(
            "TLS: certificate {}{}, key {}{}",
            cert.display(),
            sources.tls_cert.suffix(),
            key.display(),
            sources.tls_key.suffix()
        ),
    }
}

/// What the Server holds once the seed is applied, in the order of the
/// startup summary: each Database with its Roots, the authentication
/// settings with the Guest access switch, then each Database's Update
/// schedule. The Databases, the schedules and the switch are read from the
/// store, so they include what an Admin changed and the seed left alone.
pub(crate) fn log_stored(
    oidc: &Option<crate::OidcSettings>,
    cloudflare_access: &Option<crate::CloudflareAccessSettings>,
    header_auth: &crate::HeaderAuth,
    trusted_proxies: &crate::TrustedProxies,
    tunnel_on: bool,
    store: &crate::store::Store,
) -> Result<(), crate::StartError> {
    let store_error = |e: crate::store::StoreError| crate::StartError::Store(e.0);
    let databases = store.database_definitions().map_err(store_error)?;
    for db in &databases {
        for root in &db.roots {
            tracing::info!(
                "Database {}: Scan path {}, Published path {}",
                db.name,
                root.scan_path.display(),
                root.published_path
            );
        }
        if db.roots.is_empty() {
            tracing::info!("Database {}: no Roots", db.name);
        }
    }
    match oidc {
        Some(oidc) => tracing::info!(
            "Authentication: OIDC issuer {}, client id {}, client secret: {}, provider logout: {}{}",
            oidc.issuer,
            oidc.client_id,
            if oidc.client_secret.is_some() {
                "set"
            } else {
                "unset"
            },
            if oidc.provider_logout { "on" } else { "off" },
            if oidc.admin_group.is_empty() {
                String::new()
            } else {
                format!(", admin group: {}", oidc.admin_group)
            }
        ),
        None => tracing::info!("Authentication: OIDC off"),
    }
    match cloudflare_access {
        Some(access) => tracing::info!(
            "Authentication: Cloudflare Access team {}, audience tag set, auto-create {}",
            access.team,
            if access.auto_create { "on" } else { "off" }
        ),
        None => tracing::info!("Authentication: Cloudflare Access off"),
    }
    tracing::info!(
        "Authentication: trusted header {}",
        header_auth.header_name().unwrap_or("none")
    );
    if trusted_proxies.is_empty() {
        tracing::info!("Authentication: trusted proxies none");
    } else {
        tracing::info!(
            "Authentication: trusted proxies {}",
            trusted_proxies.describe()
        );
    }
    let guest = store.guest_access().map_err(store_error)?;
    tracing::info!(
        "Authentication: Guest access {}",
        if guest { "on" } else { "off" }
    );
    if tunnel_on && store.public_url().map_err(store_error)?.is_none() {
        tracing::warn!(
            "warning: the Tunnel is on but the Public URL is not set, so links copied from the web UI would not work from outside; set LOCATE64_PUBLIC_URL or the Public URL in Settings",
        );
    }
    for db in &databases {
        tracing::info!(
            "Update schedule for {}: {}",
            db.name,
            db.schedule.as_deref().unwrap_or("none")
        );
    }
    Ok(())
}
