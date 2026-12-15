//! Audit records: one structured record per audited action (sign-ins, User
//! and Access-rule changes, API tokens, Updates), kept apart from the
//! operational log so that they can be collected on their own.
//!
//! A record never carries a secret: not a password, token value, session
//! cookie, OIDC code, client secret or PKCE verifier. Callers pass only names,
//! ids and addresses; `detail` is free text for the action's own parameters
//! (never credentials).
use std::net::IpAddr;
use std::sync::Arc;

/// How an audited action ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    /// Refused or failed (a wrong password, a failed Update, ...).
    Failure,
    /// A sign-in attempt or a Guest request turned away by a rate limit.
    RateLimited,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Success => "success",
            Outcome::Failure => "failure",
            Outcome::RateLimited => "rate_limited",
        }
    }
}

/// Who acted. Kept apart from a bare name so that a system actor such as
/// the scheduler cannot be mistaken for a User who happens to share its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Actor {
    /// A signed-in User.
    User(String),
    /// Nobody signed in yet: the name a sign-in attempt used.
    Attempted(String),
    /// The Server itself (`scheduler`, `setup`).
    System(&'static str),
    /// Nobody known.
    Anonymous,
    /// A User created or signed in by the trusted proxy's header.
    TrustedHeader(String),
    /// A User created or signed in through OIDC.
    Oidc(String),
    /// A User created or signed in by Cloudflare Access.
    CloudflareAccess(String),
    /// The Guest: a request without credentials on a guest-accessible
    /// Server.
    Guest,
}

/// The kind of an [`Actor`], as `actor_kind` in a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActorKind {
    User,
    Attempted,
    System,
    Anonymous,
    TrustedHeader,
    Oidc,
    CloudflareAccess,
    Guest,
}

impl ActorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorKind::User => "user",
            ActorKind::Attempted => "attempted",
            ActorKind::System => "system",
            ActorKind::Anonymous => "anonymous",
            ActorKind::TrustedHeader => "trusted_header",
            ActorKind::Oidc => "oidc",
            ActorKind::CloudflareAccess => "cloudflare_access",
            ActorKind::Guest => "guest",
        }
    }
}

impl Actor {
    fn split(self) -> (ActorKind, String) {
        match self {
            Actor::User(n) => (ActorKind::User, n),
            Actor::Attempted(n) => (ActorKind::Attempted, n),
            Actor::System(n) => (ActorKind::System, n.to_string()),
            Actor::Anonymous => (ActorKind::Anonymous, String::new()),
            Actor::TrustedHeader(n) => (ActorKind::TrustedHeader, n),
            Actor::Oidc(n) => (ActorKind::Oidc, n),
            Actor::CloudflareAccess(n) => (ActorKind::CloudflareAccess, n),
            Actor::Guest => (ActorKind::Guest, String::new()),
        }
    }
}

/// One audited action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditRecord {
    /// Seconds since the Unix epoch, from the Server's clock.
    pub time: u64,
    /// What kind of actor `actor` names.
    pub actor_kind: ActorKind,
    /// Who acted: a User name (for a failed sign-in, the name that was
    /// tried); empty for an anonymous actor.
    pub actor: String,
    /// What was done, e.g. `sign_in`, `user.create`, `rule.add`,
    /// `token.revoke`, `update.start`. ("Update" is only ever an Index scan.)
    pub action: &'static str,
    /// What it was done to: a User name, token name or id, Database name, or
    /// the sign-in method.
    pub target: String,
    pub outcome: Outcome,
    /// The client's address, when the action came from a request.
    pub client_ip: Option<String>,
    pub detail: Option<String>,
    /// `target` is something of the Guest (its Access rules), not a User
    /// of that name.
    pub target_guest: bool,
    /// The outside sign-in the actor used, when it was one:
    /// `trusted_header` or `cloudflare_access`.
    pub via: Option<&'static str>,
}

impl AuditRecord {
    pub fn new(
        time: u64,
        actor: Actor,
        action: &'static str,
        target: impl Into<String>,
        outcome: Outcome,
    ) -> AuditRecord {
        let (actor_kind, actor) = actor.split();
        AuditRecord {
            time,
            actor_kind,
            actor,
            action,
            target: target.into(),
            outcome,
            client_ip: None,
            detail: None,
            target_guest: false,
            via: None,
        }
    }

    pub fn client_ip(mut self, ip: IpAddr) -> AuditRecord {
        self.client_ip = Some(ip.to_string());
        self
    }

    /// Sets the address when there is one.
    pub fn maybe_client_ip(self, ip: Option<IpAddr>) -> AuditRecord {
        match ip {
            Some(ip) => self.client_ip(ip),
            None => self,
        }
    }

    /// Says the actor was signed in by an outside party.
    pub fn via(mut self, via: Option<&'static str>) -> AuditRecord {
        self.via = via;
        self
    }

    /// Marks the target as the Guest's own.
    pub fn guest_target(mut self) -> AuditRecord {
        self.target_guest = true;
        self
    }

    pub fn outcome(mut self, outcome: Outcome) -> AuditRecord {
        self.outcome = outcome;
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> AuditRecord {
        self.detail = Some(detail.into());
        self
    }

    /// The record as one line of JSON (no newline inside: names with line
    /// breaks are escaped, so a User cannot forge another record).
    pub fn to_json_line(&self) -> String {
        let mut o = serde_json::Map::new();
        o.insert("type".into(), "audit".into());
        o.insert("time".into(), self.time.into());
        o.insert("actor_kind".into(), self.actor_kind.as_str().into());
        o.insert("actor".into(), self.actor.clone().into());
        if self.actor_kind == ActorKind::Guest {
            o.insert("user".into(), serde_json::Value::Null);
            o.insert("guest".into(), true.into());
        }
        o.insert("action".into(), self.action.into());
        o.insert("target".into(), self.target.clone().into());
        o.insert("outcome".into(), self.outcome.as_str().into());
        if let Some(ip) = &self.client_ip {
            o.insert("client_ip".into(), ip.clone().into());
        }
        if self.target_guest {
            o.insert("target_guest".into(), true.into());
        }
        if let Some(via) = self.via {
            o.insert("via".into(), via.into());
        }
        if let Some(d) = &self.detail {
            o.insert("detail".into(), d.clone().into());
        }
        serde_json::Value::Object(o).to_string()
    }
}

/// Where audit records go.
pub type AuditSink = Arc<dyn Fn(&AuditRecord) + Send + Sync>;

/// The default sink: one JSON line per record on stderr.
pub fn stderr_sink() -> AuditSink {
    Arc::new(|r: &AuditRecord| eprintln!("{}", r.to_json_line()))
}

/// Who asked for an action and from where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requester {
    pub actor: Actor,
    /// The client's address, when the action came from a request.
    pub client_ip: Option<IpAddr>,
    /// How the User was signed in when not by password, token or session:
    /// `trusted_header` or `cloudflare_access`.
    pub via: Option<&'static str>,
}

/// Keeps floods of one kind of record down: a record is written only when
/// none of its keys was written within its quiet period.
pub struct Throttle {
    capacity: usize,
    quiet_until: std::sync::Mutex<std::collections::HashMap<String, u64>>,
}

/// Keys kept at most per kind of record. When the table is full new keys
/// are suppressed (never written) until old ones expire: a flood cannot
/// grow the table or, by clearing it, reopen the gate.
const MAX_QUIET: usize = 10_000;

impl Default for Throttle {
    fn default() -> Self {
        Throttle::with_capacity(MAX_QUIET)
    }
}

impl Throttle {
    pub fn with_capacity(capacity: usize) -> Throttle {
        Throttle {
            capacity,
            quiet_until: Default::default(),
        }
    }

    /// Whether to write a record with these `keys` at `now`; when it does,
    /// every key stays quiet for `quiet` seconds.
    pub fn should_record(&self, keys: &[String], now: u64, quiet: u64) -> bool {
        let mut table = self.quiet_until.lock().unwrap();
        table.retain(|_, until| *until > now);
        if keys.iter().any(|k| table.contains_key(k)) || table.len() + keys.len() > self.capacity {
            return false;
        }
        for k in keys {
            table.insert(k.clone(), now + quiet.max(1));
        }
        true
    }
}

/// The kinds of record that are throttled. Each has its own table, so a
/// flood of one kind cannot silence another.
#[derive(Clone, Copy)]
pub enum Kind {
    /// Sign-ins the rate limit turned away.
    BlockedSignIn,
    /// Guest requests the per-address rate limits turned away.
    GuestRateLimited,
    /// Refused requests to Admin routes.
    Forbidden,
    /// Wrong setup tokens.
    SetupFailure,
    /// Trusted-header sign-ins naming nobody who may sign in.
    HeaderSignIn,
    /// Cloudflare Access sign-ins naming nobody who may sign in.
    CloudflareAccessSignIn,
    /// Requests the Cloudflare Access gate of the tunnel port refused.
    CloudflareAccessRefused,
    /// Sign-in links that were unknown, expired or spent.
    LinkSignIn,
    /// Content, preview and thumbnail requests refused for lack of the
    /// `content` Permission.
    ContentRefused,
}

#[derive(Default)]
pub struct Throttles {
    blocked_sign_in: Throttle,
    guest_rate_limited: Throttle,
    forbidden: Throttle,
    setup_failure: Throttle,
    header_sign_in: Throttle,
    cloudflare_access_sign_in: Throttle,
    cloudflare_access_refused: Throttle,
    link_sign_in: Throttle,
    content_refused: Throttle,
}

impl Throttles {
    pub fn should_record(&self, kind: Kind, keys: &[String], now: u64, quiet: u64) -> bool {
        match kind {
            Kind::BlockedSignIn => &self.blocked_sign_in,
            Kind::GuestRateLimited => &self.guest_rate_limited,
            Kind::Forbidden => &self.forbidden,
            Kind::SetupFailure => &self.setup_failure,
            Kind::HeaderSignIn => &self.header_sign_in,
            Kind::CloudflareAccessSignIn => &self.cloudflare_access_sign_in,
            Kind::CloudflareAccessRefused => &self.cloudflare_access_refused,
            Kind::LinkSignIn => &self.link_sign_in,
            Kind::ContentRefused => &self.content_refused,
        }
        .should_record(keys, now, quiet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> Vec<String> {
        vec![k.to_string()]
    }

    #[test]
    fn a_full_throttle_suppresses_new_keys_without_clearing_and_frees_them_on_expiry() {
        let t = Throttle::with_capacity(2);
        assert!(t.should_record(&key("a"), 0, 10));
        assert!(t.should_record(&key("b"), 0, 10));
        assert!(!t.should_record(&key("c"), 1, 10), "full: suppressed");
        assert!(
            !t.should_record(&key("a"), 1, 10),
            "still quiet, not cleared"
        );
        assert!(t.should_record(&key("c"), 10, 10), "expired keys make room");
    }

    #[test]
    fn filling_one_kind_does_not_silence_another() {
        let t = Throttles::default();
        let fill: Vec<String> = (0..MAX_QUIET).map(|i| format!("k{i}")).collect();
        assert!(t.should_record(Kind::BlockedSignIn, &fill, 0, 100));
        assert!(!t.should_record(Kind::BlockedSignIn, &key("new"), 1, 100));
        assert!(t.should_record(Kind::Forbidden, &key("new"), 1, 100));
        assert!(t.should_record(Kind::SetupFailure, &key("new"), 1, 100));
        assert!(t.should_record(Kind::HeaderSignIn, &key("new"), 1, 100));
    }
}
