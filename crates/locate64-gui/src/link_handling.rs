//! `locate64://` links in the GUI: the core decision ([`decide_link`]) turned
//! into platform calls and questions for the window. A link never runs
//! anything by itself: it reveals, or asks first, and programs are only ever
//! revealed.

use crate::desktop::{DesktopPlatform, PlatformError};
use locate64_core::search_window::PathState;
use locate64_core::{
    Link, LinkAction, LinkDecision, LinkError, RemapRule, classify_link_target, decide_link,
    normalise_server_url,
};
use std::path::PathBuf;

/// What the host knows that a link decision needs.
pub trait LinkContext {
    /// The Remap rules of the configured Server with this (normalised) base
    /// URL; `None` if the client has no such Server.
    fn remap_rules(&self, server: &str) -> Option<Vec<RemapRule>>;
    /// Whether the local path exists (may block on a dead share).
    fn path_state(&self, path: &str) -> PathState;
    /// Whether the file at `path` has an executable bit (Unix; `false` elsewhere).
    fn is_executable(&self, path: &str) -> bool;
}

/// What the window shows or does after a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    /// The link is malformed or not ours: tell the user why.
    Rejected(LinkError),
    /// Show `path` in full and ask whether to open it; answer with
    /// [`LinkHost::confirm_open`] or [`LinkHost::cancel_open`].
    ConfirmOpen {
        /// Names the question; an answer to an older one is ignored.
        id: u64,
        /// The local path.
        path: String,
    },
    /// The question that was up is void (a newer link replaced it).
    ConfirmDismissed,
    /// The link asked to open a program, script or shortcut; it was revealed
    /// instead.
    RevealedInstead {
        /// The local path.
        path: String,
    },
    /// No Remap rule maps the file: open Settings at the Server's Remap
    /// rules with a new rule for `prefix` ready to fill in.
    AddRemapRule {
        /// The Server's base URL.
        server: String,
        /// The Published-path folder to prefill.
        prefix: String,
    },
    /// The link names a Server this client has not configured.
    UnknownServer {
        /// The Server in the link.
        server: String,
    },
    /// The mapped file does not exist.
    NotFound {
        /// The local path.
        path: String,
    },
    /// The mapped file could not be checked.
    Unreachable {
        /// The local path.
        path: String,
    },
    /// The platform call failed.
    PlatformFailed(PlatformError),
}

/// Applies links over a platform.
pub struct LinkHost<P> {
    platform: P,
    /// The open question: its id and the path to open.
    pending: Option<(u64, String)>,
    next_question: u64,
}

impl<P: DesktopPlatform> LinkHost<P> {
    /// A host over `platform`.
    pub fn new(platform: P) -> Self {
        LinkHost {
            platform,
            pending: None,
            next_question: 0,
        }
    }

    /// Parses and applies the link `text`.
    pub fn handle(&mut self, text: &str, context: &dyn LinkContext) -> Vec<LinkEvent> {
        let link: Link = match text.trim().parse() {
            Ok(link) => link,
            Err(e) => return vec![LinkEvent::Rejected(e)],
        };
        let rules = context.remap_rules(link.server());
        // The existence and class describe the mapped file, when there is one.
        let local = rules.as_deref().and_then(|r| link.local_path(r));
        let (state, class) = match &local {
            Some(path) => (
                context.path_state(path),
                classify_link_target(path, context.is_executable(path)),
            ),
            None => (PathState::Exists, locate64_core::FileClass::Ordinary),
        };
        match decide_link(&link, rules.as_deref(), state, class) {
            LinkDecision::Reveal { path } => self.reveal(path, Vec::new()),
            LinkDecision::RevealOnly { path } => {
                self.reveal(path.clone(), vec![LinkEvent::RevealedInstead { path }])
            }
            LinkDecision::ConfirmOpen { path } => {
                debug_assert_eq!(link.action(), LinkAction::Open);
                let mut events = Vec::new();
                if self.pending.take().is_some() {
                    events.push(LinkEvent::ConfirmDismissed);
                }
                self.next_question += 1;
                let id = self.next_question;
                self.pending = Some((id, path.clone()));
                events.push(LinkEvent::ConfirmOpen { id, path });
                events
            }
            LinkDecision::Unmapped { server, prefix } => {
                vec![LinkEvent::AddRemapRule { server, prefix }]
            }
            LinkDecision::UnknownServer { server } => vec![LinkEvent::UnknownServer { server }],
            LinkDecision::NotFound { path } => vec![LinkEvent::NotFound { path }],
            LinkDecision::Unreachable { path } => vec![LinkEvent::Unreachable { path }],
        }
    }

    fn reveal(&self, path: String, on_success: Vec<LinkEvent>) -> Vec<LinkEvent> {
        match self.platform.reveal(&[PathBuf::from(path)]) {
            Ok(()) => on_success,
            Err(e) => vec![LinkEvent::PlatformFailed(e)],
        }
    }

    /// Opens the file a [`LinkEvent::ConfirmOpen`] asked about; an answer to
    /// a stale or answered question does nothing.
    pub fn confirm_open(&mut self, id: u64) -> Vec<LinkEvent> {
        match self.pending.take() {
            Some((pending, path)) if pending == id => {
                match self.platform.open(&[PathBuf::from(path)]) {
                    Ok(()) => Vec::new(),
                    Err(e) => vec![LinkEvent::PlatformFailed(e)],
                }
            }
            other => {
                self.pending = other;
                Vec::new()
            }
        }
    }

    /// Drops the question `id` unanswered.
    pub fn cancel_open(&mut self, id: u64) {
        if self.pending.as_ref().is_some_and(|(p, _)| *p == id) {
            self.pending = None;
        }
    }
}

/// The context over the real file system and the config's Servers.
pub struct NativeContext {
    /// Each configured Server's normalised base URL and Remap rules.
    servers: Vec<(String, Vec<RemapRule>)>,
    checker: crate::exists::ExistenceChecker,
}

impl NativeContext {
    /// A context for the Servers of the config file at `path`, read now:
    /// build one per link so rules added in Settings count at once. A file
    /// that cannot be read or parsed has no Servers.
    pub fn from_config_file(path: &std::path::Path) -> Self {
        let defs = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| locate64_core::Config::parse_servers_lenient(&text).ok())
            .map(|(defs, _)| defs)
            .unwrap_or_default();
        Self::new(&defs)
    }

    /// A context for the Servers `defs` of the config.
    pub fn new(defs: &[locate64_core::ServerDef]) -> Self {
        NativeContext {
            servers: defs
                .iter()
                .filter_map(|d| {
                    let url = normalise_server_url(&d.url)?;
                    Some((url, d.remap.iter().map(|r| r.to_rule()).collect()))
                })
                .collect(),
            checker: crate::exists::ExistenceChecker::native(),
        }
    }
}

impl LinkContext for NativeContext {
    fn remap_rules(&self, server: &str) -> Option<Vec<RemapRule>> {
        self.servers
            .iter()
            .find(|(url, _)| url == server)
            .map(|(_, rules)| rules.clone())
    }

    fn path_state(&self, path: &str) -> PathState {
        self.checker
            .exists(&[path.to_string()])
            .into_iter()
            .next()
            .map_or(PathState::Unreachable, |(_, state)| state)
    }

    #[cfg(unix)]
    fn is_executable(&self, path: &str) -> bool {
        use std::os::unix::fs::PermissionsExt;
        // Directories always carry the bit: only regular files count.
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }

    #[cfg(not(unix))]
    fn is_executable(&self, _: &str) -> bool {
        false
    }
}

/// The question of the confirmation before a link opens a file: the full path.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn open_link_prompt(path: &str) -> String {
    format!(
        "A link asks to open this file:\n\n{}\n\nOpen it?",
        visible(path)
    )
}

/// `text` with control and text-direction characters written out
/// (`\n`, `\u{202e}`), so a crafted path cannot lay out a dialog or reorder
/// what it shows.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let hidden = c.is_control()
            || matches!(
                c,
                '\u{061c}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{feff}'
            );
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if hidden => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// The notice line text for `event`; `None` for events that are questions
/// or need no text.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn link_event_text(event: &LinkEvent) -> Option<String> {
    let v = visible;
    Some(match event {
        LinkEvent::Rejected(why) => format!("Link rejected: {why}."),
        LinkEvent::ConfirmOpen { .. } | LinkEvent::ConfirmDismissed => return None,
        LinkEvent::RevealedInstead { path } => {
            format!(
                "{} is a program or shortcut: shown in its folder, not opened.",
                v(path)
            )
        }
        LinkEvent::AddRemapRule { server, prefix } => format!(
            "No Remap rule maps this link's path. Add a rule for {} on {} in Settings.",
            v(prefix),
            v(server)
        ),
        LinkEvent::UnknownServer { server } => {
            format!(
                "The link comes from a Server this app does not know: {}",
                v(server)
            )
        }
        LinkEvent::NotFound { path } => format!("The file is not there: {}", v(path)),
        LinkEvent::Unreachable { path } => format!("Could not check the file: {}", v(path)),
        LinkEvent::PlatformFailed(e) => crate::format::message_text(&e.message()),
    })
}
