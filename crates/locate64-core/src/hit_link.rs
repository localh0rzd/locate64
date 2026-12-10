//! Hit links: `<base>/open?db=<Database>&path=<Published path>`, the web
//! address that opens one Hit for whoever follows it.
//!
//! The model decides here what following a link does ([`HitLink::route`]) and
//! which Query matches exactly the Hit ([`HitLink::exact_query`]); the host
//! only reads the address and shows the screen the route names.

/// The Hit a link names.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HitLink {
    database: String,
    published_path: String,
}

/// Where following an address leads, and the link it held.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FollowedHitLink {
    /// The link the address holds; `None` when it is no link.
    pub link: Option<HitLink>,
    /// Where it leads.
    pub route: HitLinkRoute,
}

/// What the person following a link may see, as far as the host knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitLinkAccess {
    /// No credentials, and the Guest sees nothing: only the sign-in page is open.
    SignedOut,
    /// The Guest, who sees the Databases listed.
    Guest,
    /// A signed-in User, who sees the Databases listed.
    User,
}

/// Where following a link leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitLinkRoute {
    /// The search window, on the Hit.
    Open,
    /// The sign-in page; the Hit follows once signed in.
    SignIn,
    /// "This Hit no longer exists or you can't see it", with a way into the
    /// normal search window. Shown alike for a missing Permission and a
    /// Database or Hit that is not there.
    Gone,
}

impl HitLink {
    /// The link to the Hit at `published_path` in `database`.
    pub fn new(database: impl Into<String>, published_path: impl Into<String>) -> HitLink {
        HitLink {
            database: database.into(),
            published_path: published_path.into(),
        }
    }

    /// The link a query string names (`db=..&path=..`, a leading `?` allowed;
    /// percent-encoded UTF-8, `+` is a space). `None` unless both parameters
    /// are there once and non-empty and the encoding is sound. Other
    /// parameters are ignored.
    pub fn parse(query: &str) -> Option<HitLink> {
        let query = query.strip_prefix('?').unwrap_or(query);
        let (mut database, mut path) = (None, None);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let slot = match key {
                "db" => &mut database,
                "path" => &mut path,
                _ => continue,
            };
            if slot.is_some() {
                return None;
            }
            *slot = Some(crate::link::percent_decode(
                value,
                crate::link::Decoding::QueryValue,
            )?);
        }
        let (database, path) = (database?, path?);
        (!database.is_empty() && !path.is_empty()).then_some(HitLink::new(database, path))
    }

    /// The address that opens this Hit: `<origin>/open?db=..&path=..`, both
    /// names percent-encoded. `origin` is the Public URL, or the address the
    /// Server is reached at, with its base path; trailing slashes are dropped.
    pub fn to_url(&self, origin: &str) -> String {
        use crate::link::percent_encode_component as enc;
        format!(
            "{}/open?db={}&path={}",
            origin.trim_end_matches('/'),
            enc(&self.database),
            enc(&self.published_path)
        )
    }

    /// The Database's name.
    pub fn database(&self) -> &str {
        &self.database
    }

    /// The Published path.
    pub fn published_path(&self) -> &str {
        &self.published_path
    }

    /// A Query that matches this Hit's path, case-sensitively, and no other:
    /// an anchored path regex.
    pub fn exact_query(&self) -> String {
        let pattern = format!("^{}$", regex::escape(&self.published_path));
        // inside quotes only `\"` and `\\` are escapes
        let quoted = pattern.replace('\\', "\\\\").replace('"', "\\\"");
        format!("case: regex:\"{quoted}\"")
    }

    /// Following the address `query` (the part after `?`): the link it holds
    /// and where it leads. An address that is no link leads to the same
    /// message as a Hit that is gone, whoever follows it.
    pub fn follow(query: &str, access: HitLinkAccess, databases: &[&str]) -> FollowedHitLink {
        let link = HitLink::parse(query);
        let route = match &link {
            Some(link) => link.route(access, databases),
            None if access == HitLinkAccess::SignedOut => HitLinkRoute::SignIn,
            None => HitLinkRoute::Gone,
        };
        FollowedHitLink { link, route }
    }

    /// Where following the link leads. `databases` are the names the
    /// Server's Databases list gave: only what the follower may see.
    pub fn route(&self, access: HitLinkAccess, databases: &[&str]) -> HitLinkRoute {
        let visible = databases.contains(&self.database.as_str());
        match access {
            HitLinkAccess::SignedOut => HitLinkRoute::SignIn,
            HitLinkAccess::Guest if visible => HitLinkRoute::Open,
            HitLinkAccess::Guest => HitLinkRoute::SignIn,
            HitLinkAccess::User if visible => HitLinkRoute::Open,
            HitLinkAccess::User => HitLinkRoute::Gone,
        }
    }
}
