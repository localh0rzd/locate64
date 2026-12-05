//! Client-side Remap rules (ADR-0006): prefix substitutions from a Published
//! path to the path where this client reaches the same file.

use crate::index::canonical_published_path;

/// A Remap rule. Rules are kept per Server and tried in order; the first
/// that matches a Published path wins.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct RemapRule {
    /// The Published-path prefix the rule applies to, matched on whole path
    /// segments.
    from: String,
    /// The client target that replaces the prefix: a path on this machine.
    /// A Windows target (`X:\...` or `\\host\share`) gets backslash separators.
    to: String,
}

/// What a rule replaced: byte lengths of the prefix before and after, so
/// callers can move byte ranges onto the remapped path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemappedPrefix {
    /// Length of the replaced Published-path prefix.
    pub published_len: usize,
    /// Length of the target that replaced it in the remapped path.
    pub target_len: usize,
}

impl RemapRule {
    /// A rule from a Published-path prefix to a client target. Trailing
    /// slashes (backslashes for a Windows target) are ignored; a target of
    /// `/` is the root.
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> RemapRule {
        let to = to.into();
        // A target of `/` becomes empty here; `remap_path` joins with the
        // rest's leading slash, or answers `/` when nothing is left.
        let to = if is_windows_target(&to) {
            to.replace('/', "\\").trim_end_matches('\\').to_string()
        } else {
            to.trim_end_matches('/').to_string()
        };
        RemapRule {
            from: canonical_published_path(&from.into())
                .trim_end_matches('/')
                .to_string(),
            to,
        }
    }

    fn strip<'a>(&self, path: &'a str) -> Option<&'a str> {
        let rest = crate::index::strip_prefix_fold(path, self.from.as_str())?;
        (rest.is_empty() || rest.starts_with('/')).then_some(rest)
    }
}

/// `\\host\share` or a drive (`X:`, `X:\`).
pub(crate) fn is_windows_target(to: &str) -> bool {
    let b = to.as_bytes();
    to.starts_with("\\\\") || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// Applies the first rule that matches `published` on whole path segments
/// and returns the remapped path with what was replaced; a path no rule
/// matches comes back unchanged with `None`. The remapped path has the same
/// length as it would with `/` separators, so byte ranges in its tail keep
/// their offsets relative to the end of the prefix.
pub fn remap_path(rules: &[RemapRule], published: &str) -> (String, Option<RemappedPrefix>) {
    let Some((rule, rest)) = rules
        .iter()
        .find_map(|rule| rule.strip(published).map(|rest| (rule, rest)))
    else {
        return (published.to_string(), None);
    };
    let windows = is_windows_target(&rule.to);
    let rest = if windows {
        rest.replace('/', "\\")
    } else {
        rest.to_string()
    };
    let mut path = format!("{}{rest}", rule.to);
    if windows && rest.is_empty() && rule.to.len() == 2 {
        path.push('\\'); // a bare drive is `X:\`
    }
    if path.is_empty() {
        path.push('/');
    }
    (
        path,
        Some(RemappedPrefix {
            published_len: rule.from.len(),
            target_len: rule.to.len(),
        }),
    )
}
