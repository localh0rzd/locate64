//! The cached key set of a token issuer (an OIDC provider, a Cloudflare
//! Access team), shared by both: fetched when first needed, again after
//! [`TTL`], and again, at most every [`MIN_REFETCH`] seconds, when a token
//! names a key the set does not hold (a rotation). A failed fetch is
//! remembered for [`RETRY`] seconds, so a down issuer is not hammered by
//! every request, and tried again after that on its own.
use crate::jwt::{self, Jwk};
use crate::outbound::Outbound;
use serde_json::Value;
use std::future::Future;
use url::Url;

/// An unknown key id forces a fetch at most this often.
pub const MIN_REFETCH: u64 = 30;
/// A key set is fetched again after this long in any case.
pub const TTL: u64 = 3600;
/// A failed fetch is not tried again for this long.
pub const RETRY: u64 = 5;

struct Cached {
    keys: Vec<Jwk>,
    /// When the keys were fetched.
    at: u64,
    /// When a fetch was last tried; a forced fetch waits [`MIN_REFETCH`]
    /// from it, whether it worked or not.
    tried: u64,
}

#[derive(Default)]
struct State {
    cached: Option<Cached>,
    /// Why the last fetch failed, and when, while there are no keys.
    failed: Option<(String, u64)>,
}

#[derive(Default)]
pub struct KeyCache(tokio::sync::Mutex<State>);

/// The keys to verify a token with.
pub struct Keys {
    pub keys: Vec<Jwk>,
    /// Set when a forced fetch failed and the old keys, still good, are
    /// kept: a token that names an unknown key then cannot be told from
    /// one of a rotation the Server could not see.
    pub fetch_failed: Option<String>,
}

impl KeyCache {
    /// The issuer's keys at `url`: the cached set, or a fresh one when it
    /// is old or `force` (an unknown key id was named) and the last try is
    /// not very recent. The error says why no usable keys can be had.
    pub async fn get(
        &self,
        outbound: &Outbound,
        url: &Url,
        now: u64,
        force: bool,
    ) -> Result<Keys, String> {
        self.get_with(now, force, || fetch(outbound, url)).await
    }

    async fn get_with<F: Future<Output = Result<Vec<Jwk>, String>>>(
        &self,
        now: u64,
        force: bool,
        fetch: impl FnOnce() -> F,
    ) -> Result<Keys, String> {
        let mut state = self.0.lock().await;
        if let Some(c) = &state.cached
            && now < c.at + TTL
            && !(force && now >= c.tried + MIN_REFETCH)
        {
            return Ok(Keys {
                keys: c.keys.clone(),
                fetch_failed: None,
            });
        }
        if state.cached.is_none()
            && let Some((reason, at)) = &state.failed
            && now < at + RETRY
        {
            return Err(reason.clone());
        }
        match fetch().await {
            Ok(keys) => {
                state.failed = None;
                state.cached = Some(Cached {
                    keys: keys.clone(),
                    at: now,
                    tried: now,
                });
                Ok(Keys {
                    keys,
                    fetch_failed: None,
                })
            }
            Err(reason) => {
                // a forced fetch that fails leaves the keys that are still good
                if let Some(c) = &mut state.cached
                    && now < c.at + TTL
                {
                    c.tried = now;
                    tracing::warn!(
                        "the key set could not be fetched, keeping the old keys: {reason}"
                    );
                    return Ok(Keys {
                        keys: c.keys.clone(),
                        fetch_failed: Some(reason),
                    });
                }
                tracing::warn!("the key set could not be fetched: {reason}");
                state.cached = None;
                state.failed = Some((reason.clone(), now));
                Err(reason)
            }
        }
    }
}

async fn fetch(outbound: &Outbound, url: &Url) -> Result<Vec<Jwk>, String> {
    let response = outbound
        .get(url)
        .await
        .map_err(|e| format!("the key set: {e}"))?;
    if response.status != 200 {
        return Err(format!("the key set answered {}", response.status));
    }
    let body: Value = serde_json::from_slice(&response.body)
        .map_err(|_| "the key set did not answer JSON".to_string())?;
    let keys = jwt::parse_jwks(&body)?;
    if keys.is_empty() {
        return Err("the key set holds no usable key".into());
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    fn one_key(kid: &str) -> Vec<Jwk> {
        jwt::parse_jwks(&serde_json::json!({
            "keys": [{"kty": "RSA", "kid": kid, "n": "AQAB", "e": "AQAB"}]
        }))
        .unwrap()
    }

    /// A fake issuer: counts fetches, answers what `answer` holds.
    struct Fake {
        fetches: AtomicUsize,
        answer: std::sync::Mutex<Result<Vec<Jwk>, String>>,
    }

    impl Fake {
        fn new(answer: Result<Vec<Jwk>, String>) -> Fake {
            Fake {
                fetches: AtomicUsize::new(0),
                answer: std::sync::Mutex::new(answer),
            }
        }

        async fn get(&self, cache: &KeyCache, now: u64, force: bool) -> Result<Keys, String> {
            cache
                .get_with(now, force, || async {
                    self.fetches.fetch_add(1, SeqCst);
                    self.answer.lock().unwrap().clone()
                })
                .await
        }

        fn fetches(&self) -> usize {
            self.fetches.load(SeqCst)
        }
    }

    #[tokio::test]
    async fn a_fresh_set_is_reused_and_a_forced_fetch_waits_for_the_minimum() {
        let (cache, fake) = (KeyCache::default(), Fake::new(Ok(one_key("a"))));
        fake.get(&cache, 100, false).await.unwrap();
        fake.get(&cache, 101, false).await.unwrap();
        fake.get(&cache, 100 + MIN_REFETCH - 1, true).await.unwrap();
        assert_eq!(fake.fetches(), 1);
        fake.get(&cache, 100 + MIN_REFETCH, true).await.unwrap();
        assert_eq!(fake.fetches(), 2);
        // a forced fetch counts from the last try
        fake.get(&cache, 100 + MIN_REFETCH + 1, true).await.unwrap();
        assert_eq!(fake.fetches(), 2);
    }

    #[tokio::test]
    async fn the_set_is_fetched_again_after_the_ttl() {
        let (cache, fake) = (KeyCache::default(), Fake::new(Ok(one_key("a"))));
        fake.get(&cache, 0, false).await.unwrap();
        fake.get(&cache, TTL - 1, false).await.unwrap();
        assert_eq!(fake.fetches(), 1);
        fake.get(&cache, TTL, false).await.unwrap();
        assert_eq!(fake.fetches(), 2);
    }

    #[tokio::test]
    async fn a_failed_fetch_is_not_retried_before_the_retry_limit() {
        let (cache, fake) = (KeyCache::default(), Fake::new(Err("down".into())));
        assert_eq!(
            fake.get(&cache, 0, false).await.err().as_deref(),
            Some("down")
        );
        assert!(fake.get(&cache, RETRY - 1, false).await.is_err());
        assert_eq!(fake.fetches(), 1);
        *fake.answer.lock().unwrap() = Ok(one_key("a"));
        fake.get(&cache, RETRY, false).await.unwrap();
        assert_eq!(fake.fetches(), 2);
    }

    #[tokio::test]
    async fn an_empty_set_is_a_failure_not_a_cached_answer() {
        // `fetch` turns an empty set into an error; the cache treats it as one
        let (cache, fake) = (
            KeyCache::default(),
            Fake::new(Err("the key set holds no usable key".into())),
        );
        assert!(fake.get(&cache, 0, false).await.is_err());
        assert!(fake.get(&cache, 1, false).await.is_err());
        assert_eq!(fake.fetches(), 1);
    }

    #[tokio::test]
    async fn a_failed_forced_fetch_keeps_the_old_keys_and_says_why() {
        let (cache, fake) = (KeyCache::default(), Fake::new(Ok(one_key("a"))));
        fake.get(&cache, 0, false).await.unwrap();
        *fake.answer.lock().unwrap() = Err("down".into());
        let kept = fake.get(&cache, MIN_REFETCH, true).await.unwrap();
        assert_eq!(kept.keys.len(), 1);
        assert_eq!(kept.fetch_failed.as_deref(), Some("down"));
        // the failed try counts: no new fetch within the minimum
        let again = fake.get(&cache, MIN_REFETCH + 1, true).await.unwrap();
        assert_eq!(again.fetch_failed, None);
        assert_eq!(fake.fetches(), 2);
        // but past the TTL the old keys are no longer good
        assert!(fake.get(&cache, TTL, false).await.is_err());
    }
}
