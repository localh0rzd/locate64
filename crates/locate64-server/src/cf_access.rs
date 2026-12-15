//! Cloudflare Access (ADR 0018) in front of the tunnel port: with it on,
//! every request that comes in on the tunnel port must carry a valid
//! `Cf-Access-Jwt-Assertion` (RS256, signed by a key of the team's
//! `/cdn-cgi/access/certs`, the team as issuer, the application's audience
//! tag among `aud`), else it is a 403 `cloudflare_access_required`. A valid
//! token's `email` claim names the User the request signs in (see
//! `auth.rs`). The normal port neither needs nor believes the header.
use crate::jwt::{self, ExpectCloudflareAccess, JwtError};
use crate::keys::KeyCache;
use crate::outbound::Outbound;
use serde_json::Value;
use url::Url;

/// The header Cloudflare Access adds to every request it lets through.
pub(crate) const HEADER: &str = "cf-access-jwt-assertion";

/// The Cloudflare Access settings; off unless a team is set. Team and
/// audience are set together.
#[derive(Clone, Debug, Default)]
pub struct CloudflareAccessSettings {
    /// The team domain, e.g. `example.cloudflareaccess.com`: a host name,
    /// without scheme, port or path.
    pub team: String,
    /// The application's audience tag.
    pub audience: String,
    /// Create a User on first sign-in instead of treating them as unknown.
    pub auto_create: bool,
    /// Where the key set is fetched, instead of
    /// `https://<team>/cdn-cgi/access/certs`. For tests only, which serve it
    /// from a local address; never set by the seed file or the variables.
    #[doc(hidden)]
    pub certs_url: Option<String>,
}

impl CloudflareAccessSettings {
    /// What is wrong with the settings, if anything.
    pub fn validate(&self) -> Result<(), String> {
        let team = &self.team;
        if team.is_empty() {
            return Err("the team is empty".into());
        }
        if team.contains("://") {
            return Err(format!(
                "the team `{team}` must be a host name such as example.cloudflareaccess.com, without http:// or https://"
            ));
        }
        if team.contains('/') || team.contains(':') || team.contains('@') || team.contains('?') {
            return Err(format!(
                "the team `{team}` must be a host name without port or path, such as example.cloudflareaccess.com"
            ));
        }
        let valid = team.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
        if !valid {
            return Err(format!("the team `{team}` is not a host name"));
        }
        if self.audience.trim().is_empty() {
            return Err("the audience tag is empty".into());
        }
        Ok(())
    }
}

/// What a request's valid token said about who it is. Put on the request by
/// the gate of the tunnel port, never by a client.
#[derive(Clone, Debug)]
pub(crate) struct CloudflareAccessIdentity {
    /// The `email` claim, when the token has one.
    pub(crate) email: Option<String>,
}

/// Why a request did not pass the gate (for the log and the audit record,
/// never for the client).
pub(crate) type Denied = String;

pub struct CloudflareAccess {
    settings: CloudflareAccessSettings,
    issuer: String,
    certs: Url,
    outbound: Outbound,
    keys: KeyCache,
}

impl CloudflareAccess {
    pub fn new(mut settings: CloudflareAccessSettings) -> Result<CloudflareAccess, String> {
        settings.validate()?;
        // host names are case-insensitive; the issuer is written in lower case
        settings.team = settings.team.to_ascii_lowercase();
        let certs = settings
            .certs_url
            .clone()
            .unwrap_or_else(|| format!("https://{}/cdn-cgi/access/certs", settings.team));
        let certs = Url::parse(&certs).map_err(|_| format!("`{certs}` is not a URL"))?;
        Ok(CloudflareAccess {
            issuer: format!("https://{}", settings.team),
            certs,
            outbound: Outbound::new(None)?,
            keys: KeyCache::default(),
            settings,
        })
    }

    pub(crate) fn auto_create(&self) -> bool {
        self.settings.auto_create
    }

    /// Checks the request's token headers.
    pub(crate) async fn check(
        &self,
        headers: &axum::http::HeaderMap,
        now: u64,
    ) -> Result<CloudflareAccessIdentity, Denied> {
        let mut values = headers.get_all(HEADER).iter();
        let token = match (values.next(), values.next()) {
            (None, _) => return Err("no token".into()),
            (Some(_), Some(_)) => return Err("the token header is repeated".into()),
            (Some(v), None) => v
                .to_str()
                .map_err(|_| Denied::from("the token is not text"))?
                .trim(),
        };
        let expect = ExpectCloudflareAccess {
            issuer: &self.issuer,
            audience: &self.settings.audience,
            now,
        };
        let no_keys = |reason: String| format!("no usable keys: {reason}");
        let keys = self
            .keys
            .get(&self.outbound, &self.certs, now, false)
            .await
            .map_err(no_keys)?;
        let mut verified = jwt::verify_cloudflare_access_token(token, &keys.keys, &expect);
        if verified == Err(JwtError::UnknownKey) {
            let keys = self
                .keys
                .get(&self.outbound, &self.certs, now, true)
                .await
                .map_err(no_keys)?;
            verified = jwt::verify_cloudflare_access_token(token, &keys.keys, &expect);
            if let (Err(JwtError::UnknownKey), Some(reason)) = (&verified, keys.fetch_failed) {
                return Err(no_keys(reason));
            }
        }
        let claims = verified.map_err(|e| match e {
            JwtError::UnknownKey => "the token names an unknown key".to_string(),
            JwtError::Invalid(why) => why.to_string(),
        })?;
        Ok(CloudflareAccessIdentity {
            email: claims
                .get("email")
                .and_then(Value::as_str)
                .filter(|e| !e.is_empty())
                .map(str::to_string),
        })
    }
}
