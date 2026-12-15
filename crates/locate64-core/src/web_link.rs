//! Web links (ADR-0016): rules from a Published path prefix to a URL, resolved
//! per Hit by the Server so that no client computes an address itself.

use crate::index::{EntryKind, parent_path, published_subtree_holds};
use crate::link::encode_except;
use crate::rules::RulePath;

/// Why a [`WebLinkRule`] was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebLinkError {
    /// The prefix is not an absolute, normalised Published path.
    InvalidPrefix,
    /// The URL is not an absolute `http`/`https` URL without query or fragment.
    InvalidUrl,
}

/// A Web link rule: Hits under `prefix` open at `url`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebLinkRule {
    prefix: String,
    url: String,
    own: bool,
}

impl WebLinkRule {
    /// A validated rule. `prefix` is a Published path without a trailing
    /// slash (except `/`), also in the Windows forms `/C:/dir` and
    /// `//host/share/dir`; `url` is absolute `http` or `https` with no query
    /// or fragment. `own` marks a User's own rule, which beats the Admin's on
    /// an equal prefix.
    pub fn new(
        prefix: impl Into<String>,
        url: impl Into<String>,
        own: bool,
    ) -> Result<WebLinkRule, WebLinkError> {
        let url = url.into();
        let prefix = RulePath::new(&prefix.into())
            .map_err(|_| WebLinkError::InvalidPrefix)?
            .as_str()
            .to_string();
        if !valid_url(&url) {
            return Err(WebLinkError::InvalidUrl);
        }
        Ok(WebLinkRule { prefix, url, own })
    }

    /// The Published-path prefix.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The URL the prefix is served at.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Whether this is a User's own rule rather than the Admin's.
    pub fn is_own(&self) -> bool {
        self.own
    }
}

fn valid_url(u: &str) -> bool {
    let Some((scheme, rest)) = u.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let host = &rest[..rest.find('/').unwrap_or(rest.len())];
    // a login in the address is a credential: refuse it
    let host = if host.contains('@') { "" } else { host };
    !host.is_empty()
        && !host.starts_with(':')
        && !u.contains(['?', '#'])
        && !u.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The rule [`web_link`] resolves `published` with: the longest prefix that
/// matches on a segment boundary, an own rule over the Admin's on equal
/// prefixes, with its position in `rules`. For showing which rule applies
/// ("try a path").
pub fn matching_web_link_rule<'a>(
    published: &str,
    rules: &'a [WebLinkRule],
) -> Option<(usize, &'a WebLinkRule)> {
    rules
        .iter()
        .enumerate()
        .filter(|(_, r)| published_subtree_holds(&r.prefix, published))
        .max_by_key(|(_, r)| (r.prefix.len(), r.own))
}

/// The address `published` has under the longest-matching rule: the rule's
/// URL with the rest of the path appended, each segment percent-encoded and
/// one `/` between. A prefix matches on whole path segments (ignoring ASCII
/// case on Windows, like every path comparison there). On equal prefixes an
/// own rule wins over the Admin's. `None` when no rule matches.
pub fn web_link(published: &str, rules: &[WebLinkRule]) -> Option<String> {
    let (_, rule) = matching_web_link_rule(published, rules)?;
    let rest = if rule.prefix == "/" {
        &published[1..]
    } else {
        &published[rule.prefix.len()..]
    };
    let mut segments = rest.split('/').filter(|s| !s.is_empty()).peekable();
    if segments.peek().is_none() {
        return Some(rule.url.clone());
    }
    let mut out = rule.url.trim_end_matches('/').to_string();
    for s in segments {
        out.push('/');
        out.push_str(&encode_except(s, b"-_.!~*'()")); // encodeURIComponent
    }
    Some(out)
}

/// The Web link of the folder that holds a Hit, ending in `/`: the Hit itself
/// when `kind` is a directory, otherwise its parent Published path (a symlink
/// counts as a file). `None` when no rule covers that folder.
pub fn web_folder_link(published: &str, kind: EntryKind, rules: &[WebLinkRule]) -> Option<String> {
    let folder = if kind == EntryKind::Dir {
        published
    } else {
        parent_path(published).unwrap_or(published)
    };
    let mut link = web_link(folder, rules)?;
    if !link.ends_with('/') {
        link.push('/');
    }
    Some(link)
}
