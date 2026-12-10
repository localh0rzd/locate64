//! `locate64://` links: the web app builds them, the GUI parses them and
//! decides what to do (reveal by default; never open a program).
//!
//! Format: `locate64://reveal?server=<server-url>&db=<database>&path=<published-path>`
//! and `locate64://open?...`. Parameters are percent-encoded UTF-8, all three
//! are required, each occurs once; anything else is rejected.

use std::fmt;
use std::str::FromStr;

use crate::remap::{RemapRule, remap_path};
use crate::search_window::PathState;
use crate::server_token::normalise_server_url;

const SCHEME: &str = "locate64://";

/// What a link asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkAction {
    /// Show the file in its folder.
    Reveal,
    /// Open the file (after confirmation).
    Open,
}

impl LinkAction {
    fn name(self) -> &'static str {
        match self {
            LinkAction::Reveal => "reveal",
            LinkAction::Open => "open",
        }
    }
}

/// Why a link was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// Not a `locate64://` URL.
    WrongScheme,
    /// The action is neither `reveal` nor `open`.
    UnknownAction,
    /// A parameter is missing or empty.
    MissingParameter,
    /// A parameter occurs twice, or an unknown one is present.
    UnexpectedParameter,
    /// A percent escape is malformed or the bytes are not UTF-8.
    BadEncoding,
    /// The Server is not an `http` or `https` URL.
    BadServer,
    /// Anything else out of shape (extra path segment, fragment).
    Malformed,
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LinkError::WrongScheme => "not a locate64:// link",
            LinkError::UnknownAction => "unknown link action",
            LinkError::MissingParameter => "a link parameter is missing",
            LinkError::UnexpectedParameter => "unexpected link parameter",
            LinkError::BadEncoding => "link is not valid percent-encoded UTF-8",
            LinkError::BadServer => "link names an invalid Server",
            LinkError::Malformed => "malformed link",
        })
    }
}

impl std::error::Error for LinkError {}

/// A parsed `locate64://` link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    action: LinkAction,
    server: String,
    database: String,
    published_path: String,
}

impl Link {
    /// A link to the file at `published_path` in `database` on `server`
    /// (its base URL as configured in the client; stored normalised). Fails
    /// for what [`Link::from_str`] rejects: an empty Database or path, or a
    /// Server that is not an `http` or `https` URL.
    pub fn new(
        action: LinkAction,
        server: impl AsRef<str>,
        database: impl Into<String>,
        published_path: impl Into<String>,
    ) -> Result<Link, LinkError> {
        let server = normalise_server_url(server.as_ref()).ok_or(LinkError::BadServer)?;
        let (database, published_path) = (database.into(), published_path.into());
        if database.is_empty() || published_path.is_empty() {
            return Err(LinkError::MissingParameter);
        }
        Ok(Link {
            action,
            server,
            database,
            published_path,
        })
    }

    /// What the link asks for.
    pub fn action(&self) -> LinkAction {
        self.action
    }

    /// The Server's base URL.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// The Database name.
    pub fn database(&self) -> &str {
        &self.database
    }

    /// The Published path.
    pub fn published_path(&self) -> &str {
        &self.published_path
    }

    /// The path on this machine, or `None` when no rule maps the Published path.
    pub fn local_path(&self, rules: &[RemapRule]) -> Option<String> {
        let (path, prefix) = remap_path(rules, &self.published_path);
        prefix.map(|_| path)
    }
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{SCHEME}{}?server={}&db={}&path={}",
            self.action.name(),
            percent_encode_component(&self.server),
            percent_encode_component(&self.database),
            percent_encode_component(&self.published_path)
        )
    }
}

impl FromStr for Link {
    type Err = LinkError;

    fn from_str(s: &str) -> Result<Link, LinkError> {
        let rest = match s.get(..SCHEME.len()) {
            Some(head) if head.eq_ignore_ascii_case(SCHEME) => &s[SCHEME.len()..],
            _ => return Err(LinkError::WrongScheme),
        };
        let (action, query) = rest.split_once('?').ok_or(LinkError::MissingParameter)?;
        // One optional trailing slash after the action (`locate64://reveal/?...`).
        let action = action.strip_suffix('/').unwrap_or(action);
        let action = match action {
            "reveal" => LinkAction::Reveal,
            "open" => LinkAction::Open,
            a if a.contains(['/', '#']) => return Err(LinkError::Malformed),
            _ => return Err(LinkError::UnknownAction),
        };
        if query.contains('#') {
            return Err(LinkError::Malformed);
        }
        let (mut server, mut database, mut path) = (None, None, None);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let slot = match key {
                "server" => &mut server,
                "db" => &mut database,
                "path" => &mut path,
                _ => return Err(LinkError::UnexpectedParameter),
            };
            if slot.is_some() {
                return Err(LinkError::UnexpectedParameter);
            }
            *slot = Some(decode(value)?);
        }
        let required = |v: Option<String>| match v {
            Some(v) if !v.is_empty() => Ok(v),
            _ => Err(LinkError::MissingParameter),
        };
        Link::new(
            action,
            required(server)?,
            required(database)?,
            required(path)?,
        )
    }
}

/// `s` with every byte but `A-Za-z0-9` and `keep` percent-encoded (the UTF-8
/// bytes of non-ASCII text too).
pub(crate) fn encode_except(s: &str, keep: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || keep.contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// A name as one URL path segment or query value: every byte but
/// `A-Za-z0-9-._~` is percent-encoded (UTF-8 bytes of non-ASCII text too).
pub fn percent_encode_component(s: &str) -> String {
    encode_except(s, b"-._~")
}

/// How [`percent_decode`] reads text it is given.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decoding {
    /// Only what [`percent_encode_component`] writes: any other byte is refused.
    Strict,
    /// A query-string value as a browser writes it: any other byte stands for
    /// itself and `+` is a space.
    QueryValue,
}

/// The text `s` percent-encodes (UTF-8); `None` for a bad escape, bytes that
/// are no UTF-8, or (`Strict`) a byte that should have been escaped.
pub(crate) fn percent_decode(s: &str, mode: Decoding) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' if mode == Decoding::QueryValue => {
                out.push(b' ');
                i += 1;
            }
            c if mode == Decoding::QueryValue
                || c.is_ascii_alphanumeric()
                || matches!(c, b'-' | b'.' | b'_' | b'~') =>
            {
                out.push(c);
                i += 1;
            }
            _ => return None,
        }
    }
    String::from_utf8(out).ok()
}

fn decode(s: &str) -> Result<String, LinkError> {
    percent_decode(s, Decoding::Strict).ok_or(LinkError::BadEncoding)
}

/// Whether a link may ever open the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileClass {
    /// Data: may be opened after confirmation.
    Ordinary,
    /// An executable, script or shortcut: revealed, never opened.
    RevealOnly,
}

/// Extensions (lowercase) of programs, scripts and shortcuts.
const REVEAL_ONLY_EXTENSIONS: &[&str] = &[
    "exe",
    "com",
    "bat",
    "cmd",
    "msi",
    "msp",
    "scr",
    "pif",
    "dll",
    "cpl",
    "ps1",
    "psm1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "hta",
    "reg",
    "lnk",
    "url",
    "scf",
    "desktop",
    "app",
    "command",
    "sh",
    "bash",
    "zsh",
    "csh",
    "ksh",
    "fish",
    "py",
    "pyw",
    "pl",
    "rb",
    "php",
    "jar",
    "appimage",
    "run",
    "bin",
    "workflow",
    "action",
    "osx",
    "apk",
    "webloc",
    "inetloc",
    "fileloc",
    "terminal",
    "pkg",
    "mpkg",
    "appref-ms",
    "application",
    "settingcontent-ms",
    "library-ms",
    "searchconnector-ms",
    "msc",
    "msix",
    "appx",
    "msixbundle",
    "appxbundle",
    "inf",
    "chm",
    "ws",
    "wsc",
    "sct",
    "vb",
    "mst",
    "gadget",
    "xbap",
    "jnlp",
];

/// Classifies the local `path` of a link's file: by extension, and (on Unix)
/// by the executable bit, which the caller reads and passes as `executable`.
/// The bit counts for regular files only: directories always have it set, so
/// callers pass `false` for them.
pub fn classify_link_target(path: &str, executable: bool) -> FileClass {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    // Windows ignores trailing dots and spaces: `a.exe.` is `a.exe`.
    let name = name.trim_end_matches(['.', ' ']);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let by_ext = ext.is_some_and(|e| REVEAL_ONLY_EXTENSIONS.contains(&e.as_str()));
    if by_ext || executable {
        FileClass::RevealOnly
    } else {
        FileClass::Ordinary
    }
}

/// What the GUI does with a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkDecision {
    /// Reveal the file at `path` in its folder.
    Reveal {
        /// The local path.
        path: String,
    },
    /// Show `path` in full and open the file once the user confirms.
    ConfirmOpen {
        /// The local path.
        path: String,
    },
    /// The link asked to open a program, script or shortcut: reveal it instead.
    RevealOnly {
        /// The local path.
        path: String,
    },
    /// No Remap rule maps the Published path: offer to add one for `prefix`.
    Unmapped {
        /// The Server, to open its Remap rules.
        server: String,
        /// The Published-path folder to prefill.
        prefix: String,
    },
    /// The link names a Server this client has not configured.
    UnknownServer {
        /// The Server in the link.
        server: String,
    },
    /// The mapped path does not exist.
    NotFound {
        /// The local path.
        path: String,
    },
    /// The mapped path could not be checked (an unmounted share).
    Unreachable {
        /// The local path.
        path: String,
    },
}

/// Decides what to do with `link`. `rules` are the Remap rules of the Server
/// the link names (`None` if it is not configured); `existence` and `class`
/// describe the file at [`Link::local_path`].
pub fn decide_link(
    link: &Link,
    rules: Option<&[RemapRule]>,
    existence: PathState,
    class: FileClass,
) -> LinkDecision {
    let Some(rules) = rules else {
        return LinkDecision::UnknownServer {
            server: link.server.clone(),
        };
    };
    let Some(path) = link.local_path(rules) else {
        let p = &link.published_path;
        return LinkDecision::Unmapped {
            server: link.server.clone(),
            prefix: published_parent(p),
        };
    };
    match existence {
        PathState::Missing => return LinkDecision::NotFound { path },
        PathState::Unreachable => return LinkDecision::Unreachable { path },
        PathState::Exists => {}
    }
    match (link.action, class) {
        (LinkAction::Reveal, _) => LinkDecision::Reveal { path },
        (LinkAction::Open, FileClass::RevealOnly) => LinkDecision::RevealOnly { path },
        (LinkAction::Open, FileClass::Ordinary) => LinkDecision::ConfirmOpen { path },
    }
}

/// The folder part of a Published path: the Remap prefix to suggest. `/a.txt`
/// gives `/`; a path with no separator comes back whole.
fn published_parent(path: &str) -> String {
    match path.rfind(['/', '\\']) {
        Some(0) => path[..1].to_string(),
        Some(i) => path[..i].to_string(),
        None => path.to_string(),
    }
}
