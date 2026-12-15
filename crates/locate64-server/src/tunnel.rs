//! The tunnel port (ADR 0018): a second plain-HTTP listener on loopback that
//! serves the same app for a Cloudflare Tunnel.
//!
//! A request is marked as a Tunnel request by the listener it came in on
//! ([`TunnelRequest`], an extension no client can set), never by a header.
//! On the tunnel port the client address is `CF-Connecting-IP` when it holds
//! exactly one valid address, else the peer's; `X-Forwarded-For`,
//! `X-Forwarded-Proto`, the trusted auth header and `LOCATE64_TRUSTED_PROXIES`
//! play no part; every cookie carries `Secure`.
use crate::StartError;
use crate::api::AppState;
use axum::extract::{ConnectInfo, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// The `tunnel_bind` a Server uses when no setting names one. The Admin types
/// this address into Cloudflare's dashboard, so it must not change.
pub const DEFAULT_TUNNEL_BIND: &str = "127.0.0.1:26465";

/// The Cloudflare Tunnel's settings (ADR 0018).
#[derive(Clone)]
pub struct TunnelSettings {
    /// The tunnel token (a secret, never logged); setting it turns the
    /// Tunnel on. `None` and an empty token are the same.
    pub token: Option<String>,
    /// The tunnel port; loopback addresses only.
    pub bind: SocketAddr,
}

/// Whether a request came in on the tunnel port. Such a request trusts no
/// proxy: its client address came from a header. Extract it in a handler
/// that decides on the client address or on proxy trust.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViaTunnel(pub(crate) bool);

impl ViaTunnel {
    pub(crate) fn of(extensions: &axum::http::Extensions) -> ViaTunnel {
        ViaTunnel(extensions.get::<TunnelRequest>().is_some())
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for ViaTunnel {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &S,
    ) -> Result<ViaTunnel, Self::Rejection> {
        Ok(ViaTunnel::of(&parts.extensions))
    }
}

/// Marks a request that came in on the tunnel port.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TunnelRequest;

impl TunnelSettings {
    /// Whether the Tunnel is on: an empty token counts as unset.
    pub fn enabled(&self) -> bool {
        self.token.as_deref().is_some_and(|t| !t.trim().is_empty())
    }

    /// The tunnel port takes loopback addresses only.
    pub(crate) fn validate(&self) -> Result<(), StartError> {
        if self.bind.ip().to_canonical().is_loopback() {
            return Ok(());
        }
        Err(StartError::Seed {
            entity: "tunnel_bind".into(),
            problem: format!(
                "`{}` is not a loopback address; the tunnel port takes a loopback address such as 127.0.0.1 or ::1, with a port",
                self.bind
            ),
        })
    }
}

impl std::fmt::Debug for TunnelSettings {
    /// The token is a secret: only whether it is set.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelSettings")
            .field("token", &if self.enabled() { "set" } else { "unset" })
            .field("bind", &self.bind)
            .finish()
    }
}

/// The one address `CF-Connecting-IP` holds, if it holds exactly one.
fn connecting_ip(headers: &axum::http::HeaderMap) -> Option<IpAddr> {
    let mut values = headers.get_all("cf-connecting-ip").iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value
        .to_str()
        .ok()?
        .trim()
        .parse::<IpAddr>()
        .ok()
        .map(|ip| ip.to_canonical())
}

/// Marks the request as a Tunnel request, makes its client address the one
/// `CF-Connecting-IP` names, and removes what the tunnel port must not trust.
pub(crate) async fn mark(
    State(app): State<Arc<AppState>>,
    mut request: Request,
    next: Next,
) -> Response {
    let client = connecting_ip(request.headers());
    let headers = request.headers_mut();
    headers.remove("x-forwarded-for");
    headers.remove("x-forwarded-proto");
    if let Some(name) = app.header_auth().header_name() {
        headers.remove(name);
    }
    if let (Some(ip), Some(ConnectInfo(peer))) = (
        client,
        request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .copied(),
    ) {
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(ip, peer.port())));
    }
    request.extensions_mut().insert(TunnelRequest);
    if let Some(access) = app.cloudflare_access() {
        match access.check(request.headers(), app.clock.now()).await {
            Ok(identity) => {
                request.extensions_mut().insert(identity);
            }
            Err(reason) => return refuse(&app, request.extensions(), &reason),
        }
    }
    next.run(request).await
}

/// The answer to a request of the tunnel port that did not pass Cloudflare
/// Access: a bare 403, the reason only in the log and in one audit record
/// per client and minute (anybody can produce these without signing in).
fn refuse(app: &AppState, extensions: &axum::http::Extensions, reason: &str) -> Response {
    use crate::audit::{Actor, Kind, Outcome};
    use axum::response::IntoResponse;
    let client = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_canonical());
    tracing::debug!("Cloudflare Access refused a request: {reason}");
    let key = client.map_or_else(String::new, |ip| {
        format!("ip:{}", crate::ratelimit::key_of(ip))
    });
    if app.should_audit(Kind::CloudflareAccessRefused, &[key], 60) {
        app.audit_record(
            app.new_record(
                Actor::Anonymous,
                "sign_in",
                "cloudflare_access",
                Outcome::Failure,
            )
            .maybe_client_ip(client)
            .detail(reason.to_string()),
        );
    }
    let mut response = crate::error::ApiError::new(
        axum::http::StatusCode::FORBIDDEN,
        "cloudflare_access_required",
    )
    .into_response();
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}
