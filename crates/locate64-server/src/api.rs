//! The `/api/v1` routes and `/healthz`.
use crate::access::{
    Effect, Permission, Rule, ViewCache, Visibility, effective_all, normalise_path,
};
use crate::audit::{Actor, AuditRecord, Kind, Outcome, Requester};
use crate::auth::{
    AuthUser, Credential, MAX_NAME_CHARS, Principal, SESSION_LIFETIME, Viewer, checked_name,
    random_token, session_cookie_header,
};
use crate::clock::Clock;
use crate::error::ApiError;
use crate::events::{Audience, ConfigPart};
use crate::guest_limits::{ContentGrant, Limit};
use crate::ratelimit::SignInLimiter;
use crate::results::{ResultStore, StoredResult, VisibleSet};
use crate::store::{
    ADMIN, Store, StoreError, UserChange, UserChanged, hash_secret, valid_user_name,
};
use crate::stream::GuestEnd;
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Path, Request, State};
use axum::http::{StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use locate64_core::{
    Databases, Direction, FilterError, Hit, Order, Query, QueryZone, SearchContext, SearchOptions,
    SearchWarning, SortKey,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tokio::sync::watch;

/// Evictions from the view cache and the Export cache are each logged at
/// most this often (seconds).
const CACHE_LOG_INTERVAL: u64 = 60;

/// A debug event that is logged once, not on every request (see
/// `AppState::first_seen`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Seen {
    /// A User's Access report; the Guest's is one per Server process.
    Access(String),
    /// A User's first sign-in through the trusted header.
    Header(String),
    /// A User's first sign-in through Cloudflare Access.
    CloudflareAccessSignIn(String),
    /// A Guest visitor, by the key the limits use for them.
    Guest(String),
}

pub struct AppState {
    pub(crate) store: Store,
    pub(crate) data_dir: PathBuf,
    pub(crate) clock: Arc<dyn Clock>,
    sign_in_limiter: SignInLimiter,
    loaded: Mutex<Option<Loaded>>,
    /// Filtered views by (Database, Index version, Rule set).
    views: ViewCache,
    results: ResultStore,
    max_hits: usize,
    searches: Arc<crate::stream::PerUserSlots>,
    stream_threshold: std::time::Duration,
    max_searches_per_user: usize,
    before_paged_scan: Option<crate::SearchHook>,
    before_stream_scan: Option<crate::SearchHook>,
    /// The one-time token that sets the Admin's password; present until used.
    setup_token: Mutex<Option<String>>,
    /// Debug events already logged once per User or client (see `first_seen`).
    seen: Mutex<std::collections::HashSet<Seen>>,
    audit: crate::AuditSink,
    throttles: crate::audit::Throttles,
    pub(crate) updates: crate::updates::Updates,
    pub(crate) events: crate::events::EventBus,
    pub(crate) event_streams: Arc<crate::stream::PerUserSlots>,
    /// The Guest's per-address limits, and its open streaming searches. (Its
    /// event streams use `event_streams`, like a User's: a tab holds one.)
    guest_limits: Arc<crate::guest_limits::GuestLimits>,
    shutdown: watch::Sender<bool>,
    /// What the Tunnel is doing (see `cloudflared`).
    pub(crate) tunnel_status: crate::cloudflared::TunnelStatus,
    /// Given a permit when the Admin's password is set by the setup step, so
    /// that a Tunnel waiting for it starts without a restart.
    pub(crate) admin_password_set: tokio::sync::Notify,
    pub(crate) deployment: Deployment,
    pub(crate) thumbnails: crate::thumbnails::Thumbnails,
    pub(crate) exports: crate::exports::Exports,
    shutting_down: std::sync::atomic::AtomicBool,
    /// Cancellation tokens of the searches in flight, for a shutdown.
    search_tokens: SearchTokens,
    /// Counts the times guest access was turned off, to end the Guest's open
    /// streams, searches and downloads.
    guest_off: watch::Sender<u64>,
}

/// The cancellation tokens of the searches in flight, kept to cancel them on
/// a shutdown, or (the Guest's only) when guest access is turned off.
#[derive(Default)]
struct SearchTokens(Mutex<Vec<Registered>>);

struct Registered {
    token: std::sync::Weak<std::sync::atomic::AtomicBool>,
    is_guest: bool,
}

impl SearchTokens {
    fn register(&self, token: &Arc<std::sync::atomic::AtomicBool>, principal: &Principal) {
        let mut tokens = self.0.lock().unwrap();
        tokens.retain(|r| r.token.strong_count() > 0);
        tokens.push(Registered {
            token: Arc::downgrade(token),
            is_guest: *principal == Principal::Guest,
        });
    }

    fn cancel_all(&self) {
        self.cancel_where(|_| true);
    }

    fn cancel_guests(&self) {
        self.cancel_where(|r| r.is_guest);
    }

    fn cancel_where(&self, which: impl Fn(&Registered) -> bool) {
        self.0.lock().unwrap().retain(|r| {
            if !which(r) {
                return true;
            }
            if let Some(token) = r.token.upgrade() {
                token.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            false
        });
    }
}

/// What keeps overwriting a setting on every start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedBy {
    /// The seed file.
    Seed,
    /// An environment variable.
    Env,
}

/// What manages one Database: its definition (Roots, Transform, options)
/// and, separately, its schedule (the seed leaves an unstated one alone).
#[derive(Clone, Copy, Debug, Default)]
pub struct DatabaseManaged {
    /// What manages the Roots, Transform and options (every seeded Database
    /// has them overwritten on start).
    pub definition: Option<ManagedBy>,
    /// What manages the schedule: only set when the seed or environment
    /// states one.
    pub schedule: Option<ManagedBy>,
}

/// What manages one User's settings, each on its own (the seed overwrites
/// only what it states). The same name and shape as the model's.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct ManagedUser {
    /// The password, when the seed or environment states one.
    pub password: Option<ManagedBy>,
    /// The disabled flag, when the seed states it.
    pub disabled: Option<ManagedBy>,
    /// The Access rules, when the seed states them.
    pub rules: Option<ManagedBy>,
    /// The User itself: a seeded User is created again on restart, so
    /// deleting it is undone.
    pub exists: Option<ManagedBy>,
}

/// The Databases and Users whose settings the seed file or the environment
/// overwrites on every start.
#[derive(Default)]
pub struct Managed {
    databases: std::collections::HashMap<String, DatabaseManaged>,
    users: std::collections::HashMap<String, ManagedUser>,
    /// What manages the Global exclusion list.
    exclude: Option<ManagedBy>,
    /// The seed file or `LOCATE64_GUEST_ACCESS` states guest access, so the
    /// Admin's switch is locked.
    guest_access_locked: bool,
    /// The seed file or `LOCATE64_PUBLIC_URL` (or the old
    /// `oidc_external_url`) states the Public URL, so the Admin's field is
    /// locked.
    public_url_locked: bool,
}

impl Managed {
    /// What `seed` manages; `admin_password_from_env` says the Admin's
    /// password came from the environment rather than the seed file.
    pub fn of(seed: &crate::Seed, admin_password_from_env: bool) -> Managed {
        let by = |env: bool| if env { ManagedBy::Env } else { ManagedBy::Seed };
        let mut m = Managed {
            exclude: seed.exclude.as_ref().map(|_| by(seed.exclude_from_env)),
            guest_access_locked: seed.guest_access.is_some(),
            public_url_locked: seed.public_url.is_some(),
            ..Managed::default()
        };
        for db in &seed.databases {
            m.databases.insert(
                db.name.clone(),
                DatabaseManaged {
                    definition: Some(by(db.from_env)),
                    schedule: db.schedule.as_ref().map(|_| by(db.schedule_from_env)),
                },
            );
        }
        for user in &seed.users {
            m.users.insert(
                user.name.clone(),
                ManagedUser {
                    password: user.password.as_ref().map(|_| ManagedBy::Seed),
                    disabled: user.disabled.map(|_| ManagedBy::Seed),
                    rules: user.rules.as_ref().map(|_| ManagedBy::Seed),
                    exists: Some(ManagedBy::Seed),
                },
            );
        }
        if seed.admin_password.is_some() {
            m.users.insert(
                crate::store::ADMIN.to_string(),
                ManagedUser {
                    password: Some(by(admin_password_from_env)),
                    ..ManagedUser::default()
                },
            );
        }
        m
    }

    /// What manages the Global exclusion list; nothing when it is editable.
    pub fn exclude(&self) -> Option<ManagedBy> {
        self.exclude
    }

    /// Whether the seed or environment fixes guest access, which locks the
    /// Admin's switch.
    pub fn guest_access_locked(&self) -> bool {
        self.guest_access_locked
    }

    /// Whether the seed or environment fixes the Public URL.
    pub fn public_url_locked(&self) -> bool {
        self.public_url_locked
    }

    /// What manages the Database; nothing for one the seed does not define.
    pub fn database(&self, name: &str) -> DatabaseManaged {
        self.databases.get(name).copied().unwrap_or_default()
    }

    /// What manages the User; nothing for one the seed does not define.
    pub fn user(&self, name: &str) -> ManagedUser {
        self.users.get(name).copied().unwrap_or_default()
    }
}

/// How the Server is deployed, as far as responses depend on it.
pub struct Deployment {
    /// Which Databases and Users the seed manages.
    pub managed: Managed,
    /// The directory holding the state database and the Indexes.
    pub data_dir: PathBuf,
    /// Cookies carry `Secure` (the Server terminates TLS). Behind a trusted
    /// proxy that forwards `X-Forwarded-Proto: https` they carry it anyway.
    pub secure_cookies: bool,
    /// The normalised base path (empty or `/a/b`), which scopes the cookie.
    pub base_path: crate::BasePath,
    pub web_app: Option<crate::WebApp>,
    pub events: crate::EventSettings,
    pub content: crate::ContentSettings,
    pub header_auth: crate::HeaderAuth,
    pub trusted_proxies: crate::TrustedProxies,
    pub oidc: Option<crate::oidc::Oidc>,
    pub cloudflare_access: Option<crate::cf_access::CloudflareAccess>,
    /// The configured Server name; `None` means the request's host.
    pub server_name: Option<String>,
    /// The ffmpeg found at start-up, if any.
    pub ffmpeg: Option<PathBuf>,
    /// The SVG renderer helper found at start-up, if any.
    pub svg_renderer: Option<crate::svg::Renderer>,
}

/// Compares without stopping at the first difference.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Compares `given` with the setup token and, on a match, spends it, all
/// under one lock so that concurrent requests cannot both succeed.
fn take_setup_token(slot: &Mutex<Option<String>>, given: &str) -> bool {
    let mut slot = slot.lock().unwrap();
    if slot.as_deref().is_some_and(|t| same_secret(t, given)) {
        *slot = None;
        true
    } else {
        false
    }
}

/// The opened Indexes, kept until a Database's Index file changes.
struct Loaded {
    signature: Vec<(String, Option<FileStamp>)>,
    databases: Arc<Databases>,
}

/// Identifies one version of an Index file. An Update replaces the file by
/// renaming a new one over it, which changes the inode on unix.
#[derive(PartialEq, Eq)]
struct FileStamp {
    #[cfg(unix)]
    dev_ino: (u64, u64),
    len: u64,
    modified: SystemTime,
}

fn stamp(path: &std::path::Path) -> Option<FileStamp> {
    let m = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let dev_ino = {
        use std::os::unix::fs::MetadataExt;
        (m.dev(), m.ino())
    };
    Some(FileStamp {
        #[cfg(unix)]
        dev_ino,
        len: m.len(),
        modified: m.modified().ok()?,
    })
}

impl AppState {
    pub fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    /// A record stamped with the Server's time; add the address and detail,
    /// then hand it to [`AppState::audit_record`].
    pub(crate) fn new_record(
        &self,
        actor: Actor,
        action: &'static str,
        target: &str,
        outcome: Outcome,
    ) -> AuditRecord {
        AuditRecord::new(self.clock.now(), actor, action, target, outcome)
    }

    /// Whether a record of the throttled `kind` should be written now: it
    /// should when none of `keys` was written within the last `quiet`
    /// seconds.
    pub(crate) fn should_audit(&self, kind: Kind, keys: &[String], quiet: u64) -> bool {
        self.throttles
            .should_record(kind, keys, self.clock.now(), quiet)
    }

    /// A success record of an action by `by`, from its address.
    pub(crate) fn record_by(
        &self,
        by: &Requester,
        action: &'static str,
        target: &str,
    ) -> AuditRecord {
        self.new_record(by.actor.clone(), action, target, Outcome::Success)
            .maybe_client_ip(by.client_ip)
            .via(by.via)
    }

    pub(crate) fn audit_record(&self, record: AuditRecord) {
        (self.audit)(&record);
    }

    pub fn new(
        store: Store,
        setup_token: Option<String>,
        clock: Arc<dyn Clock>,
        audit: crate::AuditSink,
        settings: &crate::SearchSettings,
        updates: &crate::UpdateSettings,
        deployment: Deployment,
    ) -> Arc<AppState> {
        let data_dir = deployment.data_dir.clone();
        let thumbnails = crate::thumbnails::Thumbnails::new(
            &data_dir,
            &deployment.content,
            deployment.ffmpeg.clone(),
            deployment.svg_renderer.clone(),
        );
        Arc::new(AppState {
            store,
            data_dir,
            clock: clock.clone(),
            sign_in_limiter: SignInLimiter::default(),
            loaded: Mutex::new(None),
            views: ViewCache::new(settings.view_cache_views, clock.clone(), CACHE_LOG_INTERVAL),
            audit,
            throttles: Default::default(),
            results: ResultStore::new(settings.result_ttl, settings.max_stored_hits),
            max_hits: settings.max_hits,
            searches: Arc::default(),
            stream_threshold: settings.stream_threshold,
            max_searches_per_user: settings.max_concurrent_searches_per_user,
            before_paged_scan: settings.before_paged_scan.clone(),
            before_stream_scan: settings.before_stream_scan.clone(),
            setup_token: Mutex::new(setup_token),
            seen: Mutex::default(),
            updates: crate::updates::Updates::new(updates),
            events: crate::events::EventBus::new(&deployment.events),
            event_streams: Arc::default(),
            guest_limits: Arc::new(crate::guest_limits::GuestLimits::new(
                clock.clone(),
                settings.guest_searches_per_minute,
                settings.guest_streams,
                settings.guest_content_bytes_per_minute,
            )),
            shutdown: watch::channel(false).0,
            tunnel_status: crate::cloudflared::TunnelStatus::default(),
            admin_password_set: tokio::sync::Notify::new(),
            thumbnails,
            exports: crate::exports::Exports::new(
                &deployment.data_dir,
                settings.into(),
                crate::exports::ExportEnv {
                    clock: clock.clone(),
                    log_interval: CACHE_LOG_INTERVAL,
                },
                settings.export_requested.clone(),
                settings.before_export_build.clone(),
            ),
            deployment,
            shutting_down: std::sync::atomic::AtomicBool::new(false),
            search_tokens: SearchTokens::default(),
            guest_off: watch::channel(0).0,
        })
    }

    /// From now on no Update starts scanning.
    /// It also cancels every search in flight.
    pub fn begin_shutdown(&self) {
        self.shutting_down
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.shutdown.send_replace(true);
        self.search_tokens.cancel_all();
    }

    /// A cancellation token for one search: set when it is dropped, by a
    /// shutdown (at once when the Server is already shutting down) and, for
    /// the Guest's, when guest access is turned off. A Guest that is already
    /// gone (access off now, or turned off since `end` was taken, even if
    /// back on) is refused with 401, so a search never starts after the
    /// switch-off that should have ended it. Registered before the check, so
    /// a switch-off in between cancels the token either way.
    fn search_cancel(
        &self,
        principal: &Principal,
        end: &GuestEnd,
    ) -> Result<crate::stream::CancelOnDrop, ApiError> {
        let cancel = crate::stream::CancelOnDrop::new();
        self.search_tokens.register(&cancel.token(), principal);
        if self.guest_gone(principal) || end.has_fired() {
            return Err(ApiError::unauthenticated());
        }
        if self.is_shutting_down() {
            cancel.cancel();
        }
        Ok(cancel)
    }

    /// Turns a Guest limit's refusal (`Err(seconds)`) into a 429
    /// `rate_limited`, audited at most once a minute per address (all limits
    /// share that).
    fn guest_refused(&self, viewer: &Viewer, limit: Limit, seconds: u64) -> ApiError {
        if self.should_audit(Kind::GuestRateLimited, &[viewer.pool_key()], 60) {
            self.audit_record(
                self.record_by(&viewer.requester(), "guest.rate_limited", limit.name())
                    .outcome(Outcome::RateLimited),
            );
        }
        ApiError::rate_limited(limit.name(), seconds)
    }

    /// Counts a new search of the Guest against its per-minute limit. A
    /// signed-in User is never limited.
    pub(crate) fn guest_count_search(&self, viewer: &Viewer) -> Result<(), ApiError> {
        if viewer.principal != Principal::Guest {
            return Ok(());
        }
        self.guest_limits
            .count_search(viewer.client_ip)
            .map_err(|s| self.guest_refused(viewer, Limit::Searches, s))
    }

    /// Refuses the Guest early when its content budget is spent, before any
    /// work is done or audited. A User always passes.
    pub(crate) fn guest_content_check(&self, viewer: &Viewer) -> Result<(), ApiError> {
        if viewer.principal != Principal::Guest {
            return Ok(());
        }
        self.guest_limits
            .content_check(viewer.client_ip)
            .map_err(|s| self.guest_refused(viewer, Limit::ContentBytes, s))
    }

    /// Admits a response of `want` bytes to the Guest (see
    /// `GuestLimits::content_admit`); a User's costs nothing.
    pub(crate) fn guest_content_admit(
        &self,
        viewer: &Viewer,
        want: u64,
    ) -> Result<ContentGrant, ApiError> {
        if viewer.principal != Principal::Guest {
            return Ok(ContentGrant::none());
        }
        self.guest_limits
            .content_admit(viewer.client_ip, want)
            .map_err(|s| self.guest_refused(viewer, Limit::ContentBytes, s))
    }

    /// A slot for one more open streaming search of the Guest at this
    /// address, held besides its running-search slot. `None` for a User.
    pub(crate) fn guest_stream_slot(
        &self,
        viewer: &Viewer,
    ) -> Result<Option<Arc<crate::stream::SlotPermit>>, ApiError> {
        if viewer.principal != Principal::Guest {
            return Ok(None);
        }
        match self.guest_limits.stream_slot(viewer.client_ip) {
            Some(slot) => Ok(Some(slot)),
            // a stream ends when its client leaves, which nothing here
            // predicts: ask for a pause that does not hammer the Server
            None => Err(self.guest_refused(viewer, Limit::Streams, 5)),
        }
    }

    /// Whether `principal` is the Guest and guest access is off (or cannot
    /// be read).
    pub(crate) fn guest_gone(&self, principal: &Principal) -> bool {
        *principal == Principal::Guest && !self.store.guest_access().unwrap_or(false)
    }

    /// Ends what guest access let in: the Guest's searches in flight are
    /// cancelled, and its open streams and downloads are woken to end.
    pub(crate) fn close_guest_connections(&self) {
        self.search_tokens.cancel_guests();
        self.guest_off.send_modify(|n| *n += 1);
    }

    /// What ends `viewer`'s long-running response: for the Guest, guest
    /// access being turned off after this call; a User's never fires.
    pub(crate) fn guest_end_of(&self, viewer: &Viewer) -> GuestEnd {
        GuestEnd::new((viewer.principal == Principal::Guest).then(|| self.guest_off.subscribe()))
    }

    /// Turns true when a shutdown begins.
    pub(crate) fn shutdown_signal(&self) -> watch::Receiver<bool> {
        self.shutdown.subscribe()
    }

    /// Whether the credential `user` signed in with still works: the User
    /// is enabled and the session or token has not ended.
    pub(crate) fn still_signed_in(&self, user: &Viewer) -> bool {
        let Principal::User(username) = &user.principal else {
            return self.store.guest_access().unwrap_or(false);
        };
        let now = self.clock.now();
        let found = match &user.credential {
            Credential::Bearer(token) => self.store.api_token_user(&hash_secret(token)),
            Credential::Session(secret) => self.store.session_user(&hash_secret(secret), now),
            Credential::Header(name) | Credential::CloudflareAccess(name) => self
                .store
                .external_user(name, false)
                .map(|u| u.map(|u| u.name)),
            Credential::Refused | Credential::None => return false,
        };
        found.ok().flatten().as_deref() == Some(username.as_str())
    }

    pub(crate) fn header_auth(&self) -> &crate::HeaderAuth {
        &self.deployment.header_auth
    }

    pub(crate) fn cloudflare_access(&self) -> Option<&crate::cf_access::CloudflareAccess> {
        self.deployment.cloudflare_access.as_ref()
    }

    pub(crate) fn oidc(&self) -> Option<&crate::oidc::Oidc> {
        self.deployment.oidc.as_ref()
    }

    pub(crate) fn trusted_proxies(&self) -> &crate::TrustedProxies {
        &self.deployment.trusted_proxies
    }

    /// Whether `peer` may vouch for a client through headers. The tunnel
    /// port trusts no proxy: its client address came from a header itself.
    pub(crate) fn peer_is_trusted_proxy(
        &self,
        via: crate::tunnel::ViaTunnel,
        peer: std::net::IpAddr,
    ) -> bool {
        !via.0 && self.trusted_proxies().is_trusted(peer)
    }

    /// The client's address: behind a trusted proxy the one it forwards.
    pub(crate) fn client_ip(
        &self,
        via: crate::tunnel::ViaTunnel,
        peer: std::net::IpAddr,
        headers: &axum::http::HeaderMap,
    ) -> std::net::IpAddr {
        if via.0 {
            peer.to_canonical()
        } else {
            self.trusted_proxies().client_ip(peer, headers)
        }
    }

    /// Whether `key` is new: debug events that would otherwise repeat on
    /// every request (a header sign-in, a Guest's visit) are logged on the
    /// first. The set is dropped when it grows large, so a flood of keys
    /// cannot use up memory; the worst effect is a repeated line.
    pub(crate) fn first_seen(&self, key: Seen) -> bool {
        const MAX_KEYS: usize = 4096;
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= MAX_KEYS {
            seen.clear();
        }
        seen.insert(key)
    }

    /// `first_seen` for debug events: false at once when debug logging is
    /// off, so no key is recorded for a line that would not be printed.
    pub(crate) fn debug_first_seen(&self, key: Seen) -> bool {
        tracing::enabled!(tracing::Level::DEBUG) && self.first_seen(key)
    }

    /// Logs a successful sign-in at debug level, and starts the User's
    /// access report over: the next request of the new session says which
    /// Access rules applied (see `visibility_of`).
    pub(crate) fn log_sign_in(&self, user: &str, method: &str) {
        tracing::debug!("Sign-in: `{user}` signed in with {method}");
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&Seen::Access(user.to_string()));
    }

    pub(crate) fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn updates_idle(&self) -> bool {
        self.updates.is_idle()
    }

    pub(crate) fn has_web_app(&self) -> bool {
        self.deployment.web_app.is_some()
    }

    pub(crate) fn base_path(&self) -> &str {
        self.deployment.base_path.as_str()
    }

    /// A cookie other than the session's, with the Server's `Secure` rule.
    pub(crate) fn cookie_named(
        &self,
        name: &str,
        value: &str,
        max_age: u64,
        path: &str,
        same_site: crate::auth::SameSite,
    ) -> axum::http::HeaderValue {
        crate::auth::cookie_header(
            name,
            value,
            max_age,
            self.deployment.secure_cookies,
            path,
            same_site,
        )
    }

    pub(crate) fn cookie(&self, value: &str, max_age: u64) -> axum::http::HeaderValue {
        session_cookie_header(
            value,
            max_age,
            self.deployment.secure_cookies,
            self.deployment.base_path.as_str(),
        )
    }

    /// The Databases to search, reopened only when an Index file was
    /// replaced (an Update swaps the file atomically).
    pub(crate) fn databases(&self) -> Result<(Arc<Databases>, Vec<String>), StoreError> {
        let names = self.store.database_names()?;
        let signature: Vec<_> = names
            .iter()
            .map(|n| {
                let stat = stamp(&locate64_core::index_path(&self.data_dir, n));
                (n.clone(), stat)
            })
            .collect();
        let mut loaded = self.loaded.lock().unwrap();
        if let Some(l) = loaded.as_ref()
            && l.signature == signature
        {
            return Ok((l.databases.clone(), names));
        }
        let databases = Arc::new(Databases::open_named(&self.data_dir, &names));
        *loaded = Some(Loaded {
            signature,
            databases: databases.clone(),
        });
        Ok((databases, names))
    }
}

impl From<FilterError> for ApiError {
    fn from(_: FilterError) -> Self {
        ApiError::internal()
    }
}

impl AppState {
    /// Sets what the Tunnel is doing and tells the Admins when it changed.
    pub(crate) fn set_tunnel_state(&self, state: crate::cloudflared::TunnelState) {
        if self.tunnel_status.set(state) {
            self.config_changed(ConfigPart::Tunnel, None, Audience::Admins);
        }
    }

    /// `connected` or `connecting` while cloudflared runs (see `TunnelStatus`).
    pub(crate) fn set_tunnel_running(&self, connected: bool) {
        if self.tunnel_status.set_if_running(connected) {
            self.config_changed(ConfigPart::Tunnel, None, Audience::Admins);
        }
    }

    /// Tells the connected clients that `part` of the state changed.
    pub(crate) fn config_changed(
        &self,
        part: ConfigPart,
        database: Option<&str>,
        audience: Audience,
    ) {
        self.events.publish_config(part, database, audience);
    }

    /// Those (Users and the Guest) who can see `database` now; read before
    /// a delete, so the event of the delete can still be addressed.
    pub(crate) fn owners_seeing(&self, database: &str) -> std::collections::HashSet<String> {
        let names = [database.to_string()];
        let mut owners: Vec<String> = self
            .store
            .list_users()
            .map(|u| u.into_iter().map(|u| u.name).collect())
            .unwrap_or_default();
        owners.push(crate::store::GUEST.to_string());
        owners
            .into_iter()
            .filter(|o| {
                self.visibility_of(o, &names)
                    .is_ok_and(|v| v.contains_key(database))
            })
            .collect()
    }

    /// What `username` may see of each Database; hidden ones are absent.
    pub(crate) fn visibility_of(
        &self,
        username: &str,
        databases: &[String],
    ) -> Result<VisibleSet, ApiError> {
        Ok(effective_all(&self.store, username, databases)?
            .into_iter()
            .filter(|(_, e)| e.visibility != Visibility::Hidden)
            .map(|(d, e)| (d, e.visibility))
            .collect())
    }

    /// On the first request of a User's session, logs at debug level which
    /// Access rules and Rule set apply to each Database they can see. Called
    /// for a request of the User (or the Guest) itself, with every Database
    /// considered, not for the Databases one endpoint happens to ask about.
    ///
    /// Once per sign-in of a User (a new password or OIDC sign-in starts it
    /// over). The Guest is one principal, so its Access line appears once
    /// per Server process; the `Guest request from` line appears once per
    /// visitor (see `Viewer`).
    pub(crate) fn log_access(&self, username: &str) {
        if !self.debug_first_seen(Seen::Access(username.to_string())) {
            return;
        }
        let Ok(names) = self.store.database_names() else {
            return;
        };
        let Ok(effective) = effective_all(&self.store, username, &names) else {
            return;
        };
        let admin = self.store.is_admin(username).unwrap_or(false);
        let who = if username == crate::store::GUEST {
            "Guest".to_string()
        } else {
            format!("`{username}`")
        };
        let mut seen: Vec<_> = effective
            .iter()
            .filter(|(_, e)| e.visibility != Visibility::Hidden)
            .collect();
        seen.sort_by(|a, b| a.0.cmp(b.0));
        for (database, e) in &seen {
            let what = if admin {
                "the whole Database (Admin, no Access rules)".to_string()
            } else {
                e.describe()
            };
            tracing::debug!("Access: {who}, Database `{database}`: {what}");
        }
        if seen.is_empty() {
            tracing::debug!("Access: {who}: no Database visible");
        }
    }

    /// The Databases as `username` sees them (hidden ones omitted, the rest
    /// replaced by the cached view of their Rule set), limited to the
    /// Databases in `only` when given.
    /// A name that is unknown or hidden from `username` is refused the same
    /// way, so a request cannot probe for hidden Databases. Also returns what
    /// the User may see of each Database kept.
    pub(crate) fn databases_selected(
        &self,
        username: &str,
        only: Option<&[String]>,
    ) -> Result<(Arc<Databases>, VisibleSet), ApiError> {
        let (all, names) = self.databases()?;
        let mut visibility = self.visibility_of(username, &names)?;
        if let Some(only) = only {
            if let Some(bad) = only.iter().find(|n| !visibility.contains_key(*n)) {
                return Err(ApiError::unknown_database(bad));
            }
            visibility.retain(|n, _| only.contains(n));
        }
        if only.is_none()
            && names
                .iter()
                .all(|n| visibility.get(n) == Some(&Visibility::Full))
        {
            return Ok((all, visibility));
        }
        let restricted = all.restricted(
            |name| visibility.contains_key(name),
            |index| match index.database().and_then(|n| visibility.get(n)) {
                Some(Visibility::Restricted(rules)) => Ok(self.views.view(index, rules)?),
                Some(Visibility::Full) => Ok(index.clone()),
                // `visible` lets only Databases with a visibility through
                Some(Visibility::Hidden) | None => Err(ApiError::internal()),
            },
        )?;
        Ok((Arc::new(restricted), visibility))
    }
}

impl From<StoreError> for ApiError {
    fn from(_: StoreError) -> Self {
        ApiError::internal()
    }
}

pub(crate) type Shared = State<Arc<AppState>>;

/// The web app's answer for `path`, or the JSON 404 when it has none.
fn web_app_response(app: &AppState, path: &str, headers: &axum::http::HeaderMap) -> Response {
    match &app.deployment.web_app {
        Some(web) => web.respond(path, headers),
        None if path == "/" => Some(crate::web_app::hint()),
        None => None,
    }
    .unwrap_or_else(|| ApiError::not_found().into_response())
}

/// Anything no route matched: the web app for a GET of a path outside
/// `/api`, else the JSON 404.
async fn web_app_or_not_found(
    State(app): Shared,
    method: axum::http::Method,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    let path = uri.path();
    let is_api = path == "/api" || path.starts_with("/api/");
    if is_api || !matches!(method, axum::http::Method::GET | axum::http::Method::HEAD) {
        return ApiError::not_found().into_response();
    }
    web_app_response(&app, path, &headers)
}

/// `{base path}/`, which a nested router does not see as its own `/`.
pub(crate) async fn web_root(State(app): Shared, headers: axum::http::HeaderMap) -> Response {
    web_app_response(&app, "/", &headers)
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/v1/version", get(version))
        .route("/api/v1/session", post(sign_in).delete(sign_out))
        .route("/api/v1/user", get(current_user))
        .route("/api/v1/tokens", get(list_tokens).post(create_token))
        .route("/api/v1/tokens/{id}", delete(revoke_token))
        .route("/api/v1/search", post(search))
        .route("/api/v1/search/{id}", get(search_page))
        .route("/api/v1/events", get(crate::events::events))
        .route("/api/v1/setup/admin-password", post(set_admin_password))
        .route("/api/v1/users", get(list_users).post(create_user))
        .route(
            "/api/v1/users/{name}",
            patch(change_user).delete(delete_user),
        )
        .route("/api/v1/users/{name}/rules", get(list_rules).post(add_rule))
        .route(
            "/api/v1/users/{name}/rules/{id}",
            put(replace_rule).delete(delete_rule),
        )
        .route("/api/v1/users/{name}/effective-rules", get(effective_rules))
        .route(
            "/api/v1/guest/rules",
            get(list_guest_rules).post(add_guest_rule),
        )
        .route(
            "/api/v1/guest/rules/{id}",
            put(replace_guest_rule).delete(delete_guest_rule),
        )
        .route("/api/v1/guest/effective-rules", get(guest_effective_rules))
        .route("/api/v1/user/effective-rules", get(own_effective_rules))
        .route(
            "/api/v1/admin/settings/guest-access",
            get(get_guest_access).put(put_guest_access),
        )
        .route(
            "/api/v1/admin/settings/public-url",
            get(get_public_url).put(put_public_url),
        )
        .route("/api/v1/server-info", get(server_info))
        .route("/api/v1/admin/metrics", get(metrics))
        .route("/api/v1/admin/tunnel", get(tunnel_status))
        .fallback(web_app_or_not_found)
        .method_not_allowed_fallback(|| async { ApiError::method_not_allowed() })
        .merge(crate::databases_api::routes())
        .merge(crate::browse_api::routes())
        .merge(crate::content::routes())
        .merge(crate::exports::routes())
        .merge(crate::saved_searches::routes())
        .merge(crate::web_links_api::routes())
        .merge(crate::admin_credentials::routes())
        .merge(crate::oidc::routes())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            secure_cookies_behind_https_proxy,
        ))
        .layer(axum::middleware::map_response(private_unless_stated))
        .with_state(state)
}

/// Whether the client reached the Server over HTTPS: the Server terminates
/// TLS, the request came in on the tunnel port (a Tunnel always reaches the
/// visitor over https), or a trusted proxy says so.
pub(crate) fn client_on_https(
    app: &AppState,
    via: crate::tunnel::ViaTunnel,
    peer: Option<std::net::IpAddr>,
    headers: &axum::http::HeaderMap,
) -> bool {
    app.deployment.secure_cookies || via.0 || forwarded_https(app, via, peer, headers)
}

/// Whether the request came through a trusted proxy that says the client
/// used HTTPS: the first `X-Forwarded-Proto` value, set by the proxy nearest
/// the client. From any other peer the header is ignored.
fn forwarded_https(
    app: &AppState,
    via: crate::tunnel::ViaTunnel,
    peer: Option<std::net::IpAddr>,
    headers: &axum::http::HeaderMap,
) -> bool {
    peer.is_some_and(|ip| app.peer_is_trusted_proxy(via, ip))
        && headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"))
}

/// A response that states no `Cache-Control` may not be stored by a shared
/// cache: Cloudflare caches by file extension, and file names, Hits,
/// previews, thumbnails and file bytes are for the one User who asked.
async fn private_unless_stated(mut response: Response) -> Response {
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(axum::http::HeaderValue::from_static("private, no-cache"));
    response
}

/// Every cookie the Server sets carries `Secure` when the client is on
/// HTTPS, also when a proxy terminates TLS and the Server itself only sees
/// plain HTTP. Without it a session cookie would also be sent over plain
/// HTTP to the same host, before the proxy's redirect to HTTPS.
async fn secure_cookies_behind_https_proxy(
    State(app): Shared,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let via = crate::tunnel::ViaTunnel::of(request.extensions());
    let add_secure =
        !app.deployment.secure_cookies && client_on_https(&app, via, peer, request.headers());
    let mut response = next.run(request).await;
    if add_secure {
        let headers = response.headers_mut();
        let cookies: Vec<_> = headers
            .get_all(header::SET_COOKIE)
            .iter()
            .cloned()
            .collect();
        headers.remove(header::SET_COOKIE);
        for cookie in cookies {
            let secured = cookie
                .to_str()
                .ok()
                .filter(|c| !c.contains("; Secure"))
                .and_then(|c| axum::http::HeaderValue::from_str(&format!("{c}; Secure")).ok());
            headers.append(header::SET_COOKIE, secured.unwrap_or(cookie));
        }
    }
    response
}

/// A JSON body whose rejection is the shared error shape.
pub(crate) struct ApiJson<T>(pub(crate) T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(v)| ApiJson(v))
            .map_err(|_| ApiError::invalid_request())
    }
}

/// The signed-in Admin; any other User is refused with 403 (and, at most
/// once a minute per User, recorded).
pub(crate) struct AdminUser(pub(crate) AuthUser);

impl AdminUser {
    pub(crate) fn requester(&self) -> Requester {
        self.0.requester()
    }

    /// An audit record of an action by the Admin, from this address.
    pub(crate) fn record(&self, app: &AppState, action: &'static str, target: &str) -> AuditRecord {
        self.0.record(app, action, target)
    }
}

impl FromRequestParts<Arc<AppState>> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<AppState>) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, app).await?;
        if app.store.is_admin(&user.username)? {
            Ok(AdminUser(user))
        } else {
            // a User probing admin routes is bounded to one record a minute
            let key = format!("forbidden:{}", user.username);
            if app.should_audit(Kind::Forbidden, &[key], 60) {
                app.audit_record(
                    user.record(app, "forbidden", parts.uri.path())
                        .outcome(Outcome::Failure),
                );
            }
            Err(ApiError::new(StatusCode::FORBIDDEN, "forbidden"))
        }
    }
}

#[derive(Deserialize)]
struct SignIn {
    username: String,
    password: String,
}

/// Starts a cookie session for `user`: drops expired sessions, stores a new
/// one (as a hash) and returns the `Set-Cookie` value carrying its secret.
pub(crate) fn start_session(
    app: &AppState,
    user: &str,
    now: u64,
) -> Result<axum::http::HeaderValue, StoreError> {
    app.store.purge_expired_sessions(now)?;
    let secret = random_token();
    app.store
        .create_session(user, &hash_secret(&secret), now + SESSION_LIFETIME)?;
    Ok(app.cookie(&secret, SESSION_LIFETIME))
}

async fn sign_in(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: crate::tunnel::ViaTunnel,
    headers: axum::http::HeaderMap,
    ApiJson(body): ApiJson<SignIn>,
) -> Result<Response, ApiError> {
    // before the name is used as a limiter key
    if body.username.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::invalid_request());
    }
    let now = app.clock.now();
    // behind a trusted proxy the peer is the proxy, not the client
    let client = app.client_ip(via, peer.ip(), &headers);
    let attempt = app
        .sign_in_limiter
        .begin(&body.username, client, now)
        .map_err(|retry_after| {
            // One record per address (an IPv6 /64 counts as one) and one per
            // name while the block lasts, whatever names or addresses the
            // flood varies; the first name tried is in the record.
            let keys = [
                format!("addr:{}", crate::ratelimit::key_of(client)),
                format!("name:{}", body.username.to_lowercase()),
            ];
            if app.should_audit(Kind::BlockedSignIn, &keys, retry_after) {
                app.audit_record(
                    app.new_record(
                        Actor::Attempted(body.username.clone()),
                        "sign_in",
                        "password",
                        Outcome::RateLimited,
                    )
                    .client_ip(client)
                    .detail(format!("retry after {retry_after} s")),
                );
            }
            ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts")
                .with_args(json!({"retry_after": retry_after}))
                .with_retry_after(retry_after)
        })?;
    let store_app = app.clone();
    let tried = body.username.clone();
    let user = crate::task::spawn_blocking(move || {
        store_app
            .store
            .verify_password(&body.username, &body.password)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    let Some(username) = user else {
        app.audit_record(
            app.new_record(
                Actor::Attempted(tried),
                "sign_in",
                "password",
                Outcome::Failure,
            )
            .client_ip(client),
        );
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
        ));
    };
    app.sign_in_limiter.succeeded(attempt);
    let cookie = start_session(&app, &username, now)?;
    app.log_sign_in(&username, "password");
    app.audit_record(
        app.new_record(
            Actor::User(username.clone()),
            "sign_in",
            "password",
            Outcome::Success,
        )
        .client_ip(client),
    );
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(json!({"username": username})),
    )
        .into_response())
}

/// Ends the session the request's cookie belongs to. An API token or a
/// trusted-header sign-in has no session to end: that is a 400 (revoke the
/// token instead; the proxy owns the header sign-in). A session from an OIDC
/// browser sign-in answers `200` with the provider's `logout_url` for the
/// browser to go to (when the provider logout is on and possible), else `204`.
async fn sign_out(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: crate::tunnel::ViaTunnel,
    headers: axum::http::HeaderMap,
    user: AuthUser,
) -> Result<Response, ApiError> {
    let Credential::Session(secret) = user.credential else {
        return Err(ApiError::invalid_request());
    };
    let hash = hash_secret(&secret);
    let id_token = app.store.take_session(&hash)?;
    let clear = [(header::SET_COOKIE, app.cookie("", 0))];
    if let (Some(id_token), Some(oidc)) = (id_token, app.oidc()) {
        if let Some(logout_url) = oidc
            .logout_url(&app, via, peer.ip(), &headers, &id_token)
            .await
        {
            // the address carries the ID token: never cached
            return Ok((
                clear,
                [(header::CACHE_CONTROL, "no-store")],
                Json(json!({"logout_url": logout_url})),
            )
                .into_response());
        }
    }
    Ok((StatusCode::NO_CONTENT, clear).into_response())
}

async fn current_user(State(app): Shared, user: Viewer) -> Result<Json<Value>, ApiError> {
    let Principal::User(username) = user.principal else {
        return Ok(Json(json!({"guest": true})));
    };
    let is_admin = app.store.is_admin(&username)?;
    // how the User is signed in: a session (or token), or Cloudflare Access
    let sign_in = user.credential.sign_in_kind();
    let mut body =
        json!({"username": username, "is_admin": is_admin, "guest": false, "sign_in": sign_in});
    // the provider account behind an admin-group OIDC session, for the header
    if let Credential::Session(secret) = &user.credential
        && let Some(account) = app.store.session_oidc_account(&hash_secret(secret))?
    {
        body["oidc_account"] = json!(account);
    }
    Ok(Json(body))
}

#[derive(Deserialize)]
struct NewToken {
    name: String,
}

/// Creates an API token for `by`'s User and records it; the one path every
/// token takes (the token endpoint and the OIDC handoff). Returns the
/// stored token's data and its value, which is shown once.
pub(crate) fn mint_api_token(
    app: &AppState,
    by: &Requester,
    username: &str,
    name: &str,
) -> Result<(crate::store::TokenInfo, String), ApiError> {
    let name = checked_name(name).ok_or_else(ApiError::invalid_request)?;
    let secret = format!("l64_{}", random_token());
    let info =
        app.store
            .create_api_token(username, name, &hash_secret(&secret), app.clock.now())?;
    app.audit_record(app.record_by(by, "token.create", name));
    Ok((info, secret))
}

/// Creates an API token; its value is shown here, once.
async fn create_token(
    State(app): Shared,
    user: AuthUser,
    ApiJson(body): ApiJson<NewToken>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (info, secret) = mint_api_token(&app, &user.requester(), &user.username, &body.name)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": info.id,
            "name": info.name,
            "created": info.created,
            "token": secret,
        })),
    ))
}

/// An API token as listed: never its value.
pub(crate) fn token_json(t: &crate::store::TokenInfo) -> Value {
    json!({"id": t.id, "name": t.name, "created": t.created})
}

async fn list_tokens(State(app): Shared, user: AuthUser) -> Result<Json<Value>, ApiError> {
    let tokens: Vec<Value> = app
        .store
        .list_api_tokens(&user.username)?
        .into_iter()
        .map(|t| token_json(&t))
        .collect();
    Ok(Json(Value::Array(tokens)))
}

async fn revoke_token(
    State(app): Shared,
    user: AuthUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if app.store.delete_api_token(&user.username, id)? {
        app.audit_record(user.record(&app, "token.revoke", &id.to_string()));
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize)]
struct SetAdminPassword {
    token: String,
    password: String,
}

fn invalid_setup_token() -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "invalid_setup_token")
}

/// First run: the holder of the one-time setup token chooses the Admin's
/// password, once.
async fn set_admin_password(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: crate::tunnel::ViaTunnel,
    headers: axum::http::HeaderMap,
    ApiJson(body): ApiJson<SetAdminPassword>,
) -> Result<StatusCode, ApiError> {
    if body.password.is_empty() {
        return Err(ApiError::invalid_request());
    }
    let client = app.client_ip(via, peer.ip(), &headers);
    // the setup endpoint has no rate limit, so wrong tokens are recorded
    // once a minute per address; never the token
    let refuse = |app: &AppState| {
        let key = format!("setup:{}", crate::ratelimit::key_of(client));
        if app.should_audit(Kind::SetupFailure, &[key], 60) {
            app.audit_record(
                app.new_record(
                    Actor::Anonymous,
                    "admin_password.set",
                    ADMIN,
                    Outcome::Failure,
                )
                .client_ip(client)
                .detail("wrong setup token"),
            );
        }
        invalid_setup_token()
    };
    if !take_setup_token(&app.setup_token, &body.token) {
        return Err(refuse(&app));
    }
    // From here on the token is spent; give it back if the write fails.
    let restore = |app: &AppState| *app.setup_token.lock().unwrap() = Some(body.token.clone());
    let password = body.password.clone();
    let hash = crate::task::spawn_blocking(move || crate::store::hash_password(&password))
        .await
        .ok()
        .and_then(Result::ok);
    let Some(hash) = hash else {
        restore(&app);
        return Err(ApiError::internal());
    };
    match app.store.set_admin_password_if_unset(&hash) {
        Ok(true) => app.admin_password_set.notify_one(),
        Ok(false) => {
            // a valid token, but the Admin already has a password: said as
            // it is, and not throttled (the token is spent by it)
            app.audit_record(
                app.new_record(
                    Actor::Anonymous,
                    "admin_password.set",
                    ADMIN,
                    Outcome::Failure,
                )
                .client_ip(client)
                .detail("Admin password already set"),
            );
            return Err(invalid_setup_token());
        }
        Err(e) => {
            restore(&app);
            return Err(e.into());
        }
    }
    app.audit_record(
        app.new_record(
            Actor::System("setup"),
            "admin_password.set",
            ADMIN,
            Outcome::Success,
        )
        .client_ip(client),
    );
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn admin_protected() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "admin_protected")
}

fn user_json(u: &crate::store::UserInfo) -> Value {
    json!({"name": u.name, "is_admin": u.is_admin, "disabled": u.disabled})
}

async fn list_users(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let users: Vec<Value> = app
        .store
        .list_users()?
        .iter()
        .map(|u| {
            let mut v = user_json(u);
            v["managed"] = json!(app.deployment.managed.user(&u.name));
            v
        })
        .collect();
    Ok(Json(Value::Array(users)))
}

#[derive(Deserialize)]
struct NewUser {
    name: String,
    password: String,
}

async fn hash_in_background(password: String) -> Result<String, ApiError> {
    crate::task::spawn_blocking(move || crate::store::hash_password(&password))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

async fn create_user(
    State(app): Shared,
    admin: AdminUser,
    ApiJson(body): ApiJson<NewUser>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if !valid_user_name(&body.name) || body.password.is_empty() {
        return Err(ApiError::invalid_request());
    }
    let hash = hash_in_background(body.password).await?;
    if !app.store.create_user(&body.name, &hash)? {
        return Err(ApiError::new(StatusCode::CONFLICT, "user_exists"));
    }
    app.audit_record(admin.record(&app, "user.create", &body.name));
    app.config_changed(ConfigPart::Users, None, Audience::Admins);
    Ok((
        StatusCode::CREATED,
        Json(json!({"name": body.name, "is_admin": false, "disabled": false})),
    ))
}

#[derive(Deserialize)]
struct UserPatch {
    name: Option<String>,
    disabled: Option<bool>,
    password: Option<String>,
}

async fn change_user(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<UserPatch>,
) -> Result<Json<Value>, ApiError> {
    if body.name.as_deref().is_some_and(|n| !valid_user_name(n))
        || body.password.as_deref().is_some_and(str::is_empty)
    {
        return Err(ApiError::invalid_request());
    }
    if app.store.is_admin(&name)? && (body.name.is_some() || body.disabled == Some(true)) {
        return Err(admin_protected());
    }
    // which fields change, never their values
    let mut fields = Vec::new();
    if body.name.is_some() {
        fields.push("name");
    }
    if body.disabled.is_some() {
        fields.push("disabled");
    }
    if body.password.is_some() {
        fields.push("password");
    }
    let new_name = body.name.clone();
    let password_hash = match body.password {
        Some(p) => Some(hash_in_background(p).await?),
        None => None,
    };
    let keep_session = match &admin.0.credential {
        Credential::Session(secret) => Some(hash_secret(secret)),
        _ => None,
    };
    let change = UserChange {
        new_name: body.name.clone(),
        disabled: body.disabled,
        password_hash,
        keep_session,
    };
    match app.store.change_user(&name, &change)? {
        UserChanged::Done => {}
        UserChanged::NotFound => return Err(ApiError::not_found()),
        UserChanged::NameTaken => return Err(ApiError::new(StatusCode::CONFLICT, "user_exists")),
    }
    app.config_changed(ConfigPart::Users, None, Audience::Admins);
    // one record, when something changed; never the values
    if !fields.is_empty() {
        let mut detail = format!("changed: {}", fields.join(", "));
        if let Some(new) = &new_name {
            detail.push_str(&format!("; renamed to {new}"));
        }
        app.audit_record(admin.record(&app, "user.change", &name).detail(detail));
    }
    let current = body.name.unwrap_or(name);
    let user = app
        .store
        .list_users()?
        .into_iter()
        .find(|u| u.name == current)
        .ok_or_else(ApiError::internal)?;
    Ok(Json(user_json(&user)))
}

async fn delete_user(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    if app.store.is_admin(&name)? {
        return Err(admin_protected());
    }
    if app.store.delete_user(&name)? {
        app.audit_record(admin.record(&app, "user.delete", &name));
        app.config_changed(ConfigPart::Users, None, Audience::Admins);
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize)]
struct RuleBody {
    database: String,
    /// A Published path; absent for the whole Database.
    path: Option<String>,
    effect: String,
    permission: Option<String>,
}

fn rule_json(id: i64, r: &Rule) -> Value {
    json!({
        "id": id,
        "database": r.database,
        "path": r.path,
        "effect": r.effect.as_str(),
        "permission": r.permission.as_str(),
    })
}

/// Checks a rule's body against the stored Databases and path rules.
fn checked_rule(app: &AppState, owner: &Principal, body: RuleBody) -> Result<Rule, ApiError> {
    let effect = Effect::parse(&body.effect).ok_or_else(ApiError::invalid_request)?;
    let permission = match body.permission.as_deref() {
        None => Permission::Metadata,
        Some(p) => Permission::parse(p).ok_or_else(ApiError::invalid_request)?,
    };
    let path = body
        .path
        .as_deref()
        .map(normalise_path)
        .transpose()
        .map_err(|_| ApiError::invalid_request())?;
    if app.store.is_admin(owner.owner())? {
        // the Admin sees everything whatever the rules say
        return Err(admin_protected());
    }
    if !app.store.database_exists(&body.database)? {
        return Err(ApiError::unknown_database(&body.database));
    }
    Ok(Rule {
        database: body.database,
        path,
        effect,
        permission,
    })
}

/// The User `name` as a rule owner; 404 when there is no such User (the
/// Guest is none: it has routes of its own).
fn existing_user(app: &AppState, name: String) -> Result<Principal, ApiError> {
    if app.store.user_exists(&name)? {
        Ok(Principal::User(name))
    } else {
        Err(ApiError::not_found())
    }
}

/// Records an Access rule that was added, replaced or deleted for `owner`.
fn audit_rule(
    app: &AppState,
    admin: &AdminUser,
    action: &'static str,
    owner: &Principal,
    id: i64,
    rule: &Rule,
) {
    let mut record = admin
        .record(app, action, owner.audit_target())
        .detail(format!(
            "rule {id}: database {} path {} effect {} permission {}",
            rule.database,
            rule.path.as_deref().unwrap_or("(whole Database)"),
            rule.effect.as_str(),
            rule.permission.as_str()
        ));
    if *owner == Principal::Guest {
        record = record.guest_target();
    }
    app.audit_record(record);
}

fn rules_of_owner(app: &AppState, owner: &Principal) -> Result<Json<Value>, ApiError> {
    let rules: Vec<Value> = app
        .store
        .rules_of(owner.owner())?
        .iter()
        .map(|r| rule_json(r.id, &r.rule))
        .collect();
    Ok(Json(Value::Array(rules)))
}

/// The rules of `owner` changed: Admins and the owner refetch the rules, and
/// the owner the Databases they can see.
fn rules_changed(app: &AppState, owner: &Principal) {
    app.config_changed(
        ConfigPart::Access,
        None,
        Audience::AdminsAnd(owner.owner().to_string()),
    );
    app.config_changed(
        ConfigPart::Databases,
        None,
        Audience::Owners(std::iter::once(owner.owner().to_string()).collect()),
    );
}

fn add_rule_of(
    app: &AppState,
    admin: &AdminUser,
    owner: &Principal,
    body: RuleBody,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let rule = checked_rule(app, owner, body)?;
    let id = app
        .store
        .add_rule(owner.owner(), &rule)?
        .ok_or_else(ApiError::not_found)?;
    audit_rule(app, admin, "rule.add", owner, id, &rule);
    rules_changed(app, owner);
    Ok((StatusCode::CREATED, Json(rule_json(id, &rule))))
}

fn replace_rule_of(
    app: &AppState,
    admin: &AdminUser,
    owner: &Principal,
    id: i64,
    body: RuleBody,
) -> Result<Json<Value>, ApiError> {
    let rule = checked_rule(app, owner, body)?;
    if app.store.replace_rule(owner.owner(), id, &rule)? {
        audit_rule(app, admin, "rule.replace", owner, id, &rule);
        rules_changed(app, owner);
        Ok(Json(rule_json(id, &rule)))
    } else {
        Err(ApiError::not_found())
    }
}

fn delete_rule_of(
    app: &AppState,
    admin: &AdminUser,
    owner: &Principal,
    id: i64,
) -> Result<StatusCode, ApiError> {
    if let Some(rule) = app.store.delete_rule(owner.owner(), id)? {
        audit_rule(app, admin, "rule.delete", owner, id, &rule);
        rules_changed(app, owner);
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

async fn list_rules(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    rules_of_owner(&app, &existing_user(&app, name)?)
}

async fn add_rule(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<RuleBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    add_rule_of(&app, &admin, &existing_user(&app, name)?, body)
}

async fn replace_rule(
    State(app): Shared,
    admin: AdminUser,
    Path((name, id)): Path<(String, i64)>,
    ApiJson(body): ApiJson<RuleBody>,
) -> Result<Json<Value>, ApiError> {
    replace_rule_of(&app, &admin, &existing_user(&app, name)?, id, body)
}

async fn delete_rule(
    State(app): Shared,
    admin: AdminUser,
    Path((name, id)): Path<(String, i64)>,
) -> Result<StatusCode, ApiError> {
    delete_rule_of(&app, &admin, &existing_user(&app, name)?, id)
}

fn guest_access_json(app: &AppState) -> Result<Value, ApiError> {
    Ok(json!({
        "enabled": app.store.guest_access()?,
        "locked": app.deployment.managed.guest_access_locked(),
    }))
}

async fn get_guest_access(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    Ok(Json(guest_access_json(&app)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GuestAccessBody {
    enabled: bool,
}

/// Turns guest access on or off at once; refused (409 `locked`) while the
/// seed file or an environment variable states it. Turning it off ends the
/// Guest's open streams.
async fn put_guest_access(
    State(app): Shared,
    admin: AdminUser,
    ApiJson(body): ApiJson<GuestAccessBody>,
) -> Result<Json<Value>, ApiError> {
    if app.deployment.managed.guest_access_locked() {
        return Err(ApiError::new(StatusCode::CONFLICT, "locked"));
    }
    app.store.set_guest_access(body.enabled)?;
    app.config_changed(ConfigPart::Settings, None, Audience::Admins);
    if !body.enabled {
        app.close_guest_connections();
    }
    app.audit_record(
        admin
            .record(&app, "guest_access.change", "guest_access")
            .detail(if body.enabled { "on" } else { "off" }),
    );
    Ok(Json(guest_access_json(&app)?))
}

/// `GET /api/v1/version`: the Server's version and its Public URL (`null`
/// when unset), so a client builds the same Hit link as the web UI.
async fn version(State(app): Shared) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "public_url": app.store.public_url()?,
    })))
}

fn public_url_json(app: &AppState) -> Result<Value, ApiError> {
    let url = app.store.public_url()?;
    let warning = url
        .as_deref()
        .and_then(|u| crate::definitions::check_public_url(u).ok())
        .and_then(|c| c.warns_http.then_some("http"));
    Ok(json!({
        "public_url": url,
        "warning": warning,
        "locked": app.deployment.managed.public_url_locked(),
    }))
}

async fn get_public_url(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    Ok(Json(public_url_json(&app)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicUrlBody {
    public_url: Option<String>,
}

/// Sets (or, with `null` or a blank text, clears) the Public URL; refused
/// (409 `locked`) while the seed or environment states it, and a 400
/// `invalid_public_url` with `args.reason` when the address is unusable.
async fn put_public_url(
    State(app): Shared,
    admin: AdminUser,
    ApiJson(body): ApiJson<PublicUrlBody>,
) -> Result<Json<Value>, ApiError> {
    if app.deployment.managed.public_url_locked() {
        return Err(ApiError::new(StatusCode::CONFLICT, "locked"));
    }
    let text = body.public_url.as_deref().map(str::trim).unwrap_or("");
    let checked = if text.is_empty() {
        None
    } else {
        Some(
            crate::definitions::check_public_url(text).map_err(|reason| {
                ApiError::new(StatusCode::BAD_REQUEST, "invalid_public_url")
                    .with_args(json!({"reason": reason}))
            })?,
        )
    };
    app.store
        .set_public_url(checked.as_ref().map(|c| c.url.as_str()))?;
    // every client reads it from /api/v1/version
    app.config_changed(ConfigPart::Settings, None, Audience::Everyone);
    app.audit_record(
        admin
            .record(&app, "public_url.change", "public_url")
            .detail(checked.as_ref().map_or("cleared", |c| c.url.as_str())),
    );
    Ok(Json(public_url_json(&app)?))
}

/// `GET /api/v1/server-info`: what a client may learn before signing in.
async fn server_info(
    State(app): Shared,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let guest_access = app.store.guest_access()?;
    let guest_has_access = guest_access
        && crate::task::spawn_blocking({
            let app = app.clone();
            move || -> Result<bool, ApiError> {
                let names = app.store.database_names()?;
                Ok(!app.visibility_of(crate::store::GUEST, &names)?.is_empty())
            }
        })
        .await
        .map_err(|_| ApiError::internal())??;
    let name = app
        .deployment
        .server_name
        .clone()
        .or_else(|| {
            headers
                .get(header::HOST)
                .and_then(|h| h.to_str().ok())
                .map(str::to_string)
        })
        // HTTP/2 has no Host header, only the request's authority
        .or_else(|| uri.authority().map(|a| a.as_str().to_string()))
        .unwrap_or_default();
    let setup_required = !app.store.admin_has_password()?;
    let mut methods = vec!["password"];
    if app.oidc().is_some() {
        methods.push("oidc");
    }
    Ok(Json(json!({
        "name": name,
        "version": env!("CARGO_PKG_VERSION"),
        "guest_access": guest_access,
        "guest_has_access": guest_has_access,
        "sign_in_methods": methods,
        "setup_required": setup_required,
    })))
}

async fn list_guest_rules(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    rules_of_owner(&app, &Principal::Guest)
}

async fn add_guest_rule(
    State(app): Shared,
    admin: AdminUser,
    ApiJson(body): ApiJson<RuleBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    add_rule_of(&app, &admin, &Principal::Guest, body)
}

async fn replace_guest_rule(
    State(app): Shared,
    admin: AdminUser,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<RuleBody>,
) -> Result<Json<Value>, ApiError> {
    replace_rule_of(&app, &admin, &Principal::Guest, id, body)
}

async fn delete_guest_rule(
    State(app): Shared,
    admin: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    delete_rule_of(&app, &admin, &Principal::Guest, id)
}

/// What the Guest can see of each Database, as `effective-rules` does for a
/// User.
async fn guest_effective_rules(
    State(app): Shared,
    _admin: AdminUser,
    axum::extract::Query(q): axum::extract::Query<PreviewQuery>,
) -> Result<Json<Value>, ApiError> {
    effective_rules_of(app, Principal::Guest, q.database).await
}

/// What the caller (a User or the Guest) can see of each Database: the
/// Admin's per-principal answer for them, cut to what they may see.
async fn own_effective_rules(
    State(app): Shared,
    viewer: Viewer,
    axum::extract::Query(q): axum::extract::Query<PreviewQuery>,
) -> Result<Json<Value>, ApiError> {
    effective_rules_of_viewer(app, viewer.principal, q.database).await
}

/// The viewer's own view of [`preview`]: Databases hidden from them are
/// absent, and naming one is refused as an unknown name is, so nothing can
/// be probed. A deny path is kept only inside one of the visible allow
/// subtrees, since any other would reveal a path the viewer cannot see.
async fn effective_rules_of_viewer(
    app: Arc<AppState>,
    owner: Principal,
    database: Option<String>,
) -> Result<Json<Value>, ApiError> {
    crate::task::spawn_blocking(move || {
        let (_, names) = app.databases()?;
        let visible = app.visibility_of(owner.owner(), &names)?;
        if let Some(o) = database.as_deref()
            && !visible.contains_key(o)
        {
            return Err(ApiError::unknown_database(o));
        }
        let Value::Array(all) = preview(&app, owner.owner(), database.as_deref())? else {
            return Err(ApiError::internal());
        };
        let own = all
            .into_iter()
            .filter(|d| {
                d["database"]
                    .as_str()
                    .is_some_and(|n| visible.contains_key(n))
            })
            .map(|mut d| {
                let allow: Vec<String> = d["allow"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a["path"].as_str().map(str::to_string))
                    .collect();
                if let Some(Value::Array(deny)) = d.get_mut("deny") {
                    deny.retain(|p| {
                        p.as_str().is_some_and(|p| {
                            allow
                                .iter()
                                .any(|a| locate64_core::published_subtree_holds(a, p))
                        })
                    });
                }
                d
            })
            .collect();
        Ok(Value::Array(own))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map(Json)
}

/// What the Tunnel is doing (spec "Status"): the state, the last error and
/// the next try of a failure, and whether Cloudflare Access is on. Never the
/// token.
async fn tunnel_status(State(app): Shared, _admin: AdminUser) -> Json<Value> {
    let state = app.tunnel_status.get();
    let (error, retry_at) = match &state {
        crate::cloudflared::TunnelState::Failed { error, retry_at } => {
            (Value::from(error.as_str()), json!(retry_at))
        }
        _ => (Value::Null, Value::Null),
    };
    // Cloudflare Access settings without a token do nothing
    let access = app.cloudflare_access().is_some() && state != crate::cloudflared::TunnelState::Off;
    Json(json!({
        "state": state.name(),
        "error": error,
        "retry_at": retry_at,
        "cloudflare_access": access,
    }))
}

/// Server counters for the Admin: the Rule-set view cache's and the Export
/// cache's, which grow with the number of distinct Rule sets (design.md §8).
async fn metrics(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let c = app.views.stats();
    let e = app.exports.stats();
    Ok(Json(metrics_body(&app, c, e)))
}

fn metrics_body(
    app: &AppState,
    c: crate::access::CacheStats,
    e: crate::exports::ExportStats,
) -> Value {
    json!({
        "view_cache": {
            "capacity": c.capacity,
            "entries": c.entries,
            "bytes": c.bytes,
            "evictions": c.evictions,
            "hits": c.hits,
            "misses": c.misses,
        },
        "export_cache": {
            "capacity_bytes": e.capacity_bytes,
            "entries": e.entries,
            "bytes": e.bytes,
            "builds": e.builds,
            "evictions": e.evictions,
        },
        "chunk_store": {
            "bytes": e.chunk_store_bytes,
            "chunks_served": e.chunks_served,
            "chunks_collected": e.chunks_collected,
        },
        "thumbnail_cache": {
            "hits": app.thumbnails.hits(),
        }
    })
}

#[derive(Deserialize)]
struct PreviewQuery {
    database: Option<String>,
}

/// What `name` can see of each Database (or of one): the effective Rule set
/// and how many Entries it leaves visible, computed on the same filtered
/// views that searches use.
async fn effective_rules(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    axum::extract::Query(q): axum::extract::Query<PreviewQuery>,
) -> Result<Json<Value>, ApiError> {
    effective_rules_of(app.clone(), existing_user(&app, name)?, q.database).await
}

async fn effective_rules_of(
    app: Arc<AppState>,
    owner: Principal,
    database: Option<String>,
) -> Result<Json<Value>, ApiError> {
    crate::task::spawn_blocking(move || preview(&app, owner.owner(), database.as_deref()))
        .await
        .map_err(|_| ApiError::internal())?
        .map(Json)
}

fn preview(app: &AppState, name: &str, only: Option<&str>) -> Result<Value, ApiError> {
    let names: Vec<String> = app
        .store
        .database_names()?
        .into_iter()
        .filter(|n| only.is_none_or(|o| o == n))
        .collect();
    if let Some(o) = only
        && names.is_empty()
    {
        return Err(ApiError::unknown_database(o));
    }
    let mut effective = effective_all(&app.store, name, &names)?;
    let (databases, _) = app.databases()?;
    let mut out = Vec::new();
    for db in names {
        let e = effective.remove(&db).ok_or_else(ApiError::internal)?;
        let index = databases
            .indexes()
            .find(|i| i.database() == Some(db.as_str()));
        let entries = match (&e.visibility, index) {
            (Visibility::Hidden, _) => Some(0),
            (_, None) => None,
            (Visibility::Full, Some(i)) => Some(i.len()),
            (Visibility::Restricted(rules), Some(i)) => Some(app.views.view(i, rules)?.len()),
        };
        out.push(json!({
            "database": db,
            "access": match e.visibility {
                Visibility::Hidden => "none",
                Visibility::Full => "full",
                Visibility::Restricted(_) => "restricted",
            },
            "allow": e.allow.iter().map(|(p, perm)| json!({"path": p, "permission": perm.as_str()})).collect::<Vec<_>>(),
            "deny": e.deny,
            "entries": entries,
        }));
    }
    Ok(Value::Array(out))
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum SortColumn {
    Ranked,
    Name,
    Path,
    Size,
    Modified,
    Created,
}

#[derive(Deserialize, Clone, Copy, Default)]
enum SortDirection {
    #[default]
    #[serde(rename = "asc")]
    Ascending,
    #[serde(rename = "desc")]
    Descending,
}

#[derive(Deserialize, Clone)]
struct SearchRequest {
    query: String,
    /// Databases to search; all that the User can see when absent.
    databases: Option<Vec<String>>,
    /// `ranked` (the default when absent), `name`, `path`, `size`,
    /// `modified` or `created`.
    #[serde(default = "ranked")]
    sort: SortColumn,
    /// `asc` (the default) or `desc`; ignored in Ranked order.
    #[serde(default)]
    direction: SortDirection,
    /// `false` always gets JSON pages, never an NDJSON stream.
    #[serde(default = "yes")]
    stream: bool,
    /// The searcher's IANA time zone (`Asia/Tokyo`), in which calendar dates
    /// of `modified:` / `created:` count days (ADR 0013). UTC when absent;
    /// the Server's own zone is never used. An unknown name is an invalid
    /// request.
    time_zone: Option<String>,
}

fn yes() -> bool {
    true
}

fn ranked() -> SortColumn {
    SortColumn::Ranked
}

impl SortColumn {
    fn name(self) -> &'static str {
        match self {
            SortColumn::Ranked => "ranked",
            SortColumn::Name => "name",
            SortColumn::Path => "path",
            SortColumn::Size => "size",
            SortColumn::Modified => "modified",
            SortColumn::Created => "created",
        }
    }
}

impl SearchRequest {
    fn order(&self) -> Order {
        let direction = match self.direction {
            SortDirection::Ascending => Direction::Ascending,
            SortDirection::Descending => Direction::Descending,
        };
        let key = match self.sort {
            SortColumn::Ranked => return Order::Ranked,
            SortColumn::Name => SortKey::Name,
            SortColumn::Path => SortKey::Path,
            SortColumn::Size => SortKey::Size,
            SortColumn::Modified => SortKey::Modified,
            SortColumn::Created => SortKey::Created,
        };
        Order::By(key, direction)
    }
}

#[derive(Deserialize)]
struct PageParams {
    offset: Option<usize>,
}

/// `POST /api/v1/search`: the first page of a sorted result or, when the
/// evaluation outlasts the Streaming threshold, an NDJSON stream (see
/// [`crate::stream`]).
async fn search(
    State(app): Shared,
    user: Viewer,
    ApiJson(req): ApiJson<SearchRequest>,
) -> Result<Response, ApiError> {
    let slot = app
        .searches
        .acquire(&user.pool_key(), app.max_searches_per_user)
        .ok_or_else(|| ApiError::too_many_searches(app.max_searches_per_user))?;
    // a new search counts once, here; page fetches are another endpoint, and
    // a search that turns into a stream is not counted again
    app.guest_count_search(&user)?;
    let prepared = {
        let app = app.clone();
        let owner = user.owner().to_string();
        let req = req.clone();
        crate::task::spawn_blocking(move || prepare(&app, &owner, &req))
            .await
            .map_err(|_| ApiError::internal())??
    };
    let prepared = Arc::new(prepared);

    // When the request is dropped (the client went away), this stops the
    // paged evaluation; on the threshold it does so on purpose.
    // taken before the first check, so no switch-off falls between them
    let end = app.guest_end_of(&user);
    let paged_cancel = app.search_cancel(&user.principal, &end)?;
    if !req.stream || !app.stream_threshold.is_zero() {
        let mut paged = {
            let (app, prepared, slot) = (app.clone(), prepared.clone(), slot.clone());
            let owner = user.owner().to_string();
            let token = paged_cancel.token();
            crate::task::spawn_blocking(move || {
                let _slot = slot;
                if let Some(hook) = &app.before_paged_scan {
                    (hook.0)(&token);
                }
                run_paged(&app, &owner, &prepared, &token)
            })
        };
        if !req.stream {
            let page = paged.await.map_err(|_| ApiError::internal())??;
            return match page {
                Some(p) => Ok(Json(p).into_response()),
                // cancelled by guest access being turned off
                None if app.guest_gone(&user.principal) || end.has_fired() => {
                    Err(ApiError::unauthenticated())
                }
                None => Err(ApiError::internal()),
            };
        }
        let done = match tokio::time::timeout(app.stream_threshold, &mut paged).await {
            Ok(done) => done,
            // Too slow: stop the paged evaluation (it looks at the token
            // between scan chunks and runs of Hits built, so it ends
            // promptly) and stream instead. The work done so far is lost:
            // at most one threshold's worth plus that short wait.
            Err(_) => {
                paged_cancel.cancel();
                paged.await
            }
        };
        // A paged search that finished anyway, in the race with the
        // threshold, is the answer: its result is already kept.
        return match done.map_err(|_| ApiError::internal())?? {
            Some(page) => Ok(Json(page).into_response()),
            // cancelled by guest access being turned off, not by the threshold
            None if app.guest_gone(&user.principal) || end.has_fired() => {
                Err(ApiError::unauthenticated())
            }
            None => {
                let guest = app.guest_stream_slot(&user)?;
                stream_response(app, &req, prepared, (slot, guest), &user.principal, end)
            }
        };
    }

    let guest = app.guest_stream_slot(&user)?;
    stream_response(app, &req, prepared, (slot, guest), &user.principal, end)
}

/// Starts the stream's evaluation and answers with its body.
fn stream_response(
    app: Arc<AppState>,
    req: &SearchRequest,
    prepared: Arc<Prepared>,
    (running, guest): (
        Arc<crate::stream::SlotPermit>,
        Option<Arc<crate::stream::SlotPermit>>,
    ),
    principal: &Principal,
    mut end: GuestEnd,
) -> Result<Response, ApiError> {
    use crate::stream::{LineStream, QUEUED_LINES};
    let (tx, rx) = tokio::sync::mpsc::channel(QUEUED_LINES);
    let cancel = app.search_cancel(principal, &end)?;
    let token = cancel.token();
    let header_line = json!({
        "type": "header",
        "mode": "stream",
        "sort": req.sort.name(),
        "direction": match req.direction {
            SortDirection::Ascending => "asc",
            SortDirection::Descending => "desc",
        },
        "index_versions": prepared.index_versions,
    });
    let max_hits = app.max_hits;
    // the Guest's stream slot is also held by the body, so a stream whose
    // evaluation is done but whose lines are unread is still open
    let held = guest.clone();
    crate::task::spawn_blocking(move || {
        let _permits = (running, guest);
        run_stream(
            &app,
            &prepared,
            max_hits,
            header_line,
            &tx,
            &token,
            &mut end,
        );
    });
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "private, no-cache"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        axum::body::Body::from_stream(LineStream {
            rx,
            _cancel: cancel,
            _held: held,
        }),
    )
        .into_response())
}

/// Evaluates the search as a stream: the header, the Hits in batches, the
/// trailer. Ends early, without a trailer, when the client is gone.
fn run_stream(
    app: &AppState,
    prepared: &Prepared,
    max_hits: usize,
    header_line: Value,
    tx: &tokio::sync::mpsc::Sender<axum::body::Bytes>,
    cancel: &std::sync::atomic::AtomicBool,
    end: &mut GuestEnd,
) {
    use crate::stream::{BATCH_HITS, line, send_line};
    if !send_line(tx, end, line(&header_line)) {
        return;
    }
    if let Some(hook) = &app.before_stream_scan {
        (hook.0)(cancel);
    }
    let ctx = prepared.context();
    let outcome = prepared.databases.search_streaming(
        &prepared.query,
        &ctx,
        Some(max_hits),
        cancel,
        &mut |batch| {
            for part in batch.chunks(BATCH_HITS) {
                // a cancelled search stops between parts, not after the batch
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return false;
                }
                let Ok(hits) = crate::results::hits_json(&prepared.linked(part.iter().cloned()))
                else {
                    return false;
                };
                if !send_line(tx, end, line(&json!({"type": "hits", "hits": hits}))) {
                    return false;
                }
            }
            true
        },
    );
    // a cancelled stream is cut short, never closed with a trailer that
    // could be taken for the end of a complete result
    if let Ok(outcome) = outcome
        && !outcome.cancelled
    {
        let _ = send_line(
            tx,
            end,
            line(&json!({
                "type": "trailer",
                "total": outcome.total,
                "capped": outcome.capped,
                "complete": outcome.complete(),
                "warnings": outcome.warnings.iter().map(warning_json).collect::<Vec<_>>(),
            })),
        );
    }
}

/// A later page of a result: `GET /api/v1/search/{id}?offset=N`.
async fn search_page(
    State(app): Shared,
    user: Viewer,
    Path(id): Path<String>,
    axum::extract::Query(params): axum::extract::Query<PageParams>,
) -> Result<Json<Value>, ApiError> {
    let offset = params.offset.unwrap_or(0);
    crate::task::spawn_blocking(move || {
        let result = app
            .results
            .get(&id, user.owner(), app.clock.now())
            .ok_or_else(ApiError::result_expired)?;
        // rule changes apply to the next request, also to a kept result
        let names: Vec<String> = result.visibility.keys().cloned().collect();
        if app.visibility_of(user.owner(), &names)? != result.visibility {
            app.results.remove(&id);
            return Err(ApiError::result_expired());
        }
        // pages never mix Index versions: once an Update (or a delete) has
        // changed what the result was computed on, it is over
        let (all, _) = app.databases()?;
        let mut current = index_versions(&all);
        current.retain(|name, _| result.visibility.contains_key(name));
        if Value::Object(current) != result.index_versions {
            app.results.remove(&id);
            return Err(ApiError::result_expired());
        }
        result.page(&id, offset).map_err(|_| ApiError::internal())
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map(Json)
}

/// The Index version of each Database that has an Index.
fn index_versions(databases: &Databases) -> serde_json::Map<String, Value> {
    databases
        .indexes()
        .filter_map(|i| Some((i.database()?.to_string(), json!(i.version()))))
        .collect()
}

fn warning_json(w: &SearchWarning) -> Value {
    match w {
        SearchWarning::NeverUpdated { database } => {
            json!({"kind": "never_updated", "database": database})
        }
        SearchWarning::Unreadable { database, message } => {
            json!({"kind": "unreadable", "database": database, "message": message})
        }
        SearchWarning::SourceUnavailable { source, position } => {
            json!({"kind": "source_unavailable", "source": source, "position": position})
        }
    }
}

/// A search that has passed validation.
struct Prepared {
    query: Query,
    order: Order,
    /// The Query time zone the request named (UTC when it named none).
    zone: QueryZone,
    databases: Arc<Databases>,
    visibility: VisibleSet,
    index_versions: Value,
    /// The Web links that apply to the viewer (Admin's, then their own).
    web_rules: Vec<locate64_core::WebLinkRule>,
}

impl Prepared {
    /// `hits` with the viewer's Web link on each Hit under a linked prefix.
    fn linked(&self, hits: impl IntoIterator<Item = Hit>) -> Vec<Hit> {
        hits.into_iter()
            .map(|h| {
                let link = locate64_core::web_link(h.published_path(), &self.web_rules);
                let folder =
                    locate64_core::web_folder_link(h.published_path(), h.kind(), &self.web_rules);
                h.with_web_link(link).with_web_folder_link(folder)
            })
            .collect()
    }

    /// The Server's clock with the client's zone: never the Server's own.
    fn context(&self) -> SearchContext {
        SearchContext::system_clock_in(self.zone.clone())
    }
}

fn bad_query(e: locate64_core::QueryError) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_query")
        .with_args(json!({"problem": e.message}))
        .at_position(e.position)
}

/// Checks the request and selects the Databases, so that every failure is a
/// JSON error before any stream starts.
fn prepare(app: &AppState, username: &str, req: &SearchRequest) -> Result<Prepared, ApiError> {
    let order = req.order();
    let zone = match req.time_zone.as_deref() {
        None => QueryZone::UTC,
        Some(name) => QueryZone::from_name(name).ok_or_else(ApiError::invalid_request)?,
    };
    let query = Query::parse(&req.query).map_err(bad_query)?;
    if req.databases.as_ref().is_some_and(Vec::is_empty) {
        return Err(ApiError::invalid_request());
    }
    let (databases, visibility) = app.databases_selected(username, req.databases.as_deref())?;
    databases.check(&query).map_err(bad_query)?;
    let web_rules = app.store.web_link_rules(username)?;
    let index_versions = Value::Object(index_versions(&databases));
    Ok(Prepared {
        query,
        order,
        zone,
        databases,
        visibility,
        index_versions,
        web_rules,
    })
}

/// The first page of the sorted result, which is kept for later pages.
/// `None` when `cancel` was set before the search finished.
fn run_paged(
    app: &AppState,
    username: &str,
    prepared: &Prepared,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Option<Value>, ApiError> {
    let ctx = prepared.context();
    // one more than the cap tells whether the cap cut anything off
    let Some(results) = prepared
        .databases
        .search_cancellable(
            &prepared.query,
            &ctx,
            &SearchOptions::new()
                .order(prepared.order)
                .limit(app.max_hits.saturating_add(1)),
            cancel,
        )
        .map_err(bad_query)?
    else {
        return Ok(None);
    };
    let capped = results.hits.len() > app.max_hits;
    let mut hits = results.hits;
    hits.truncate(app.max_hits);
    let hits = prepared.linked(hits);
    let id = random_token();
    let result = StoredResult {
        owner: username.to_string(),
        total: hits.len(),
        hits,
        capped,
        warnings: results.warnings.iter().map(warning_json).collect(),
        index_versions: prepared.index_versions.clone(),
        visibility: prepared.visibility.clone(),
    };
    let mut page = result.page(&id, 0).map_err(|_| ApiError::internal())?;
    if !app.results.insert(id, result, app.clock.now()) {
        // too big to keep: there are no later pages to ask for
        page["result_id"] = Value::Null;
    }
    Ok(Some(page))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_for_test(store: Store, dir: &std::path::Path) -> Arc<AppState> {
        AppState::new(
            store,
            None,
            Arc::new(crate::SystemClock),
            Arc::new(|_: &AuditRecord| {}),
            &crate::SearchSettings::default(),
            &crate::UpdateSettings::default(),
            Deployment {
                data_dir: dir.to_path_buf(),
                secure_cookies: false,
                base_path: crate::BasePath::default(),
                web_app: None,
                events: crate::EventSettings::default(),
                content: crate::ContentSettings::default(),
                header_auth: crate::HeaderAuth::default(),
                oidc: None,
                cloudflare_access: None,
                server_name: None,
                ffmpeg: None,
                svg_renderer: None,
                trusted_proxies: crate::TrustedProxies::default(),
                managed: Managed::default(),
            },
        )
    }

    /// A search that starts after guest access was turned off is cancelled
    /// from the start, whatever the request's earlier check saw.
    #[test]
    fn a_guest_search_starting_after_the_switch_off_is_refused_and_one_in_flight_is_cancelled() {
        let dir = std::env::temp_dir().join(format!("l64-api-test-{}", random_token()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("state.sqlite3")).unwrap();
        store.insert_user_for_test("alice", false);
        let app = app_for_test(store, &dir);
        let alice = Principal::User("alice".into());
        let ord = std::sync::atomic::Ordering::Relaxed;
        let none = GuestEnd::new(None);
        // refused outright, while a User's search is not
        assert_eq!(
            app.search_cancel(&Principal::Guest, &none)
                .err()
                .map(|e| e.code()),
            Some("unauthenticated")
        );
        let user = app.search_cancel(&alice, &none).ok().unwrap();
        assert!(!user.token().load(ord));
        app.store.set_guest_access(true).unwrap();
        let guest = app.search_cancel(&Principal::Guest, &none).ok().unwrap();
        assert!(!guest.token().load(ord));
        app.store.set_guest_access(false).unwrap();
        app.close_guest_connections();
        assert!(guest.token().load(ord));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Builds the non-Admin User directly in the store, so this stays a
    /// check of the Admin extractor alone.
    #[tokio::test]
    async fn admin_databases_is_forbidden_for_a_non_admin_user() {
        let dir = std::env::temp_dir().join(format!("l64-api-test-{}", random_token()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("state.sqlite3")).unwrap();
        store.insert_user_for_test("admin", true);
        store.insert_user_for_test("kid", false);
        store
            .create_api_token("kid", "t", &hash_secret("kid-token"), 0)
            .unwrap();
        store
            .create_api_token("admin", "t", &hash_secret("admin-token"), 0)
            .unwrap();
        let app = app_for_test(store, &dir);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = crate::task::spawn(async move {
            let _ = axum::serve(
                listener,
                router(app).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        let get = |token: &'static str| {
            reqwest::Client::new()
                .get(format!("http://{addr}/api/v1/admin/databases"))
                .bearer_auth(token)
                .send()
        };
        let kid = get("kid-token").await.unwrap();
        assert_eq!(kid.status(), 403);
        let body: Value = kid.json().await.unwrap();
        assert_eq!(body["code"], "forbidden");
        assert_eq!(get("admin-token").await.unwrap().status(), 200);
        task.abort();
        std::fs::remove_dir_all(dir).ok();
    }
}
