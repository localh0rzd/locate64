//! Verification of an OIDC ID token or a Cloudflare Access token (a JWS
//! compact serialisation).
//!
//! Only `RS256` is accepted, and the algorithm is fixed by this code, never
//! taken from the token or the key set: `none`, the `HS*` family (which
//! would turn a published public key into a shared secret) and every other
//! algorithm are refused, and only RSA keys are ever loaded.
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::Value;

/// How far the clock of the provider may differ from ours, in seconds.
pub const LEEWAY: u64 = 60;

/// One RSA public key of a provider's key set.
#[derive(Clone, Debug)]
pub struct Jwk {
    kid: Option<String>,
    n: Vec<u8>,
    e: Vec<u8>,
}

/// The usable keys of a JWKS document: RSA keys meant for signatures that
/// are not tied to another algorithm.
pub fn parse_jwks(doc: &Value) -> Result<Vec<Jwk>, String> {
    let keys = doc
        .get("keys")
        .and_then(Value::as_array)
        .ok_or("the key set has no `keys`")?;
    let decode = |key: &Value, field: &str| {
        key.get(field)
            .and_then(Value::as_str)
            .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
            // ring wants the big-endian number without leading zeros
            .map(|bytes| {
                let zeros = bytes.iter().take_while(|b| **b == 0).count();
                bytes[zeros..].to_vec()
            })
    };
    Ok(keys
        .iter()
        .filter(|k| k.get("kty").and_then(Value::as_str) == Some("RSA"))
        .filter(|k| k.get("use").is_none_or(|u| u.as_str() == Some("sig")))
        .filter(|k| k.get("alg").is_none_or(|a| a.as_str() == Some("RS256")))
        .filter_map(|k| {
            Some(Jwk {
                kid: k.get("kid").and_then(Value::as_str).map(str::to_string),
                n: decode(k, "n")?,
                e: decode(k, "e")?,
            })
        })
        .collect())
}

/// What an ID token must say.
pub struct Expect<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    pub now: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum JwtError {
    /// The token names a key the set does not hold: the set may be stale.
    UnknownKey,
    Invalid(&'static str),
}

fn invalid<T>(why: &'static str) -> Result<T, JwtError> {
    Err(JwtError::Invalid(why))
}

/// What a Cloudflare Access token must say: an issuer, an audience among
/// its `aud`, and times in range. It has no nonce and no authorized party.
pub struct ExpectCloudflareAccess<'a> {
    pub issuer: &'a str,
    pub audience: &'a str,
    pub now: u64,
}

/// Checks the signature, then the claims, and returns the claims.
pub fn verify_id_token(token: &str, keys: &[Jwk], expect: &Expect) -> Result<Value, JwtError> {
    let claims = verify_signature(token, keys)?;
    check_claims(&claims, expect)?;
    Ok(claims)
}

/// Checks the signature, then the claims of a Cloudflare Access token.
pub fn verify_cloudflare_access_token(
    token: &str,
    keys: &[Jwk],
    expect: &ExpectCloudflareAccess,
) -> Result<Value, JwtError> {
    let claims = verify_signature(token, keys)?;
    check_cloudflare_access_claims(&claims, expect)?;
    Ok(claims)
}

/// Checks the header and the RS256 signature and returns the payload, whose
/// claims the caller still has to check.
fn verify_signature(token: &str, keys: &[Jwk]) -> Result<Value, JwtError> {
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return invalid("the token is not three dot-separated parts");
    };
    let decode_json = |part: &str| -> Option<Value> {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
    };
    let Some(header_json) = decode_json(header) else {
        return invalid("the header is not base64url JSON");
    };
    if header_json.get("alg").and_then(Value::as_str) != Some("RS256") {
        return invalid("the algorithm is not RS256");
    }
    if header_json.get("crit").is_some() {
        return invalid("the token has critical header extensions");
    }
    let Ok(signature) = URL_SAFE_NO_PAD.decode(signature) else {
        return invalid("the signature is not base64url");
    };
    let kid = header_json.get("kid").and_then(Value::as_str);
    let candidates: Vec<&Jwk> = match kid {
        Some(kid) => keys
            .iter()
            .filter(|k| k.kid.as_deref() == Some(kid))
            .collect(),
        None => keys.iter().collect(),
    };
    if candidates.is_empty() {
        return Err(JwtError::UnknownKey);
    }
    let signed = format!("{header}.{payload}");
    let verified = candidates.iter().any(|k| {
        RsaPublicKeyComponents { n: &k.n, e: &k.e }
            .verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &signature)
            .is_ok()
    });
    if !verified {
        return invalid("the signature does not match");
    }
    let Some(claims) = decode_json(payload).filter(Value::is_object) else {
        return invalid("the payload is not a JSON object");
    };
    Ok(claims)
}

fn seconds(claims: &Value, name: &str) -> Option<f64> {
    claims.get(name).and_then(Value::as_f64)
}

fn audiences(claims: &Value) -> Option<Vec<&str>> {
    match claims.get("aud") {
        Some(Value::String(a)) => Some(vec![a.as_str()]),
        Some(Value::Array(list)) => Some(list.iter().filter_map(Value::as_str).collect()),
        _ => None,
    }
}

fn check_cloudflare_access_claims(
    claims: &Value,
    expect: &ExpectCloudflareAccess,
) -> Result<(), JwtError> {
    if claims.get("iss").and_then(Value::as_str) != Some(expect.issuer) {
        return invalid("the issuer is not the configured team");
    }
    match audiences(claims) {
        None => return invalid("the token has no audience"),
        Some(list) if !list.contains(&expect.audience) => {
            return invalid("the token is not for this application");
        }
        Some(_) => {}
    }
    check_times(claims, expect.now, false)
}

/// `exp`, `iat` and `nbf` against `now`, with the [`LEEWAY`]. An ID token
/// must have an `iat`; a Cloudflare Access token need not.
fn check_times(claims: &Value, now: u64, iat_required: bool) -> Result<(), JwtError> {
    let now = now as f64;
    let leeway = LEEWAY as f64;
    let Some(exp) = seconds(claims, "exp") else {
        return invalid("the token has no expiry");
    };
    if exp + leeway <= now {
        return invalid("the token has expired");
    }
    match seconds(claims, "iat") {
        None if iat_required => return invalid("the token has no issue time"),
        Some(iat) if iat - leeway > now => return invalid("the token was issued in the future"),
        _ => {}
    }
    if seconds(claims, "nbf").is_some_and(|nbf| nbf - leeway > now) {
        return invalid("the token is not valid yet");
    }
    Ok(())
}

fn check_claims(claims: &Value, expect: &Expect) -> Result<(), JwtError> {
    match claims.get("iss").and_then(Value::as_str) {
        Some(iss) if iss == expect.issuer => {}
        _ => return invalid("the issuer is not the configured provider"),
    }
    let Some(audiences) = audiences(claims) else {
        return invalid("the token has no audience");
    };
    if !audiences.contains(&expect.client_id) {
        return invalid("the token is not for this client");
    }
    match claims.get("azp") {
        None => {
            if audiences.len() > 1 {
                return invalid("several audiences and no authorized party");
            }
        }
        Some(azp) if azp.as_str() == Some(expect.client_id) => {}
        Some(_) => return invalid("the authorized party is another client"),
    }
    check_times(claims, expect.now, true)?;
    if claims.get("nonce").and_then(Value::as_str) != Some(expect.nonce) {
        return invalid("the nonce does not match");
    }
    Ok(())
}
