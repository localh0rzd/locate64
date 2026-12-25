//! The Web links section as flat lines (one list for every signed-in Server):
//! the Admin's list (editable for the Admin, read-only for a User), the
//! User's own list and "try a path" with the rule that matched. The window
//! decides nothing: which lists are editable, which rows are wrong and why,
//! what is being stored and what the test finds come from the model's view; a
//! control becomes a model event.
//!
//! The model loads the lists only once its Web links category is the open
//! one; the window lists its lines only on that category's page, and while the
//! category is not open there are no lines.

use crate::format::message_text;
use locate64_core::settings_window::{
    SaveMark, SavedKey, SettingsCategory, SettingsWindowEvent as Ev, ViewState, WebLinkListView,
    WebLinkScope, WebLinksServerView,
};

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebLinkKind {
    /// A Server's title.
    Server = 0,
    /// "Loading..." while the lists are fetched.
    Loading = 1,
    /// Why the lists could not be fetched, with a Retry.
    LoadError = 2,
    /// A list's title (and whether it is read-only).
    Heading = 3,
    /// One link of a list.
    Row = 4,
    /// A list's form for one more link.
    AddForm = 5,
    /// A list's "Saving…", or why the last store failed.
    Status = 6,
    /// The "try a path" box.
    TestPath = 7,
    /// What "try a path" found.
    TestResult = 8,
}

/// What a line stands for: with its kind, what the line is while others come
/// and go around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebLinkRef {
    /// The Server's base URL.
    pub server: String,
    /// The list; `None` on the Server's own lines.
    pub scope: Option<WebLinkScope>,
    /// The link, on a row's line.
    pub id: Option<u64>,
}

/// The text and state of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebLinkLine {
    pub kind: WebLinkKind,
    /// A title, the "try a path" text or the address it found.
    pub text: String,
    /// A row's prefix, or the add form's.
    pub prefix: String,
    /// A row's URL, or the add form's.
    pub url: String,
    /// What is wrong with the prefix.
    pub prefix_error: String,
    /// What is wrong with the URL.
    pub url_error: String,
    /// A load or store error, or the rule "try a path" matched.
    pub note: String,
    /// The fields and buttons of the line can be used (the list is the
    /// viewer's to edit).
    pub editable: bool,
    /// The row is the one "try a path" matched.
    pub matched: bool,
    /// The URL field takes the keyboard focus (the row "Add a web link for
    /// me…" added).
    pub focus_url: bool,
    /// A store is in flight.
    pub saving: bool,
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebLinkAct {
    /// A row's field was typed into, with both texts.
    Typed { prefix: String, url: String },
    /// A row's field was left or Return pressed in it, with both texts.
    Commit { prefix: String, url: String },
    /// A row's Remove button.
    Remove,
    /// A field of the add form was typed into, with both texts.
    NewTyped { prefix: String, url: String },
    /// The add form's button, with its two fields.
    Add { prefix: String, url: String },
    /// A Server's Retry.
    Retry,
    /// The "try a path" box was typed into.
    TestEdited(String),
}

fn line(kind: WebLinkKind, text: &str) -> WebLinkLine {
    WebLinkLine {
        kind,
        text: text.into(),
        prefix: String::new(),
        url: String::new(),
        prefix_error: String::new(),
        url_error: String::new(),
        note: String::new(),
        editable: false,
        matched: false,
        focus_url: false,
        saving: false,
    }
}

fn scope_title(scope: WebLinkScope, editable: bool) -> &'static str {
    // TODO(fluent): these texts.
    match (scope, editable) {
        (WebLinkScope::Admin, true) => "Links for everyone",
        (WebLinkScope::Admin, false) => "Links set by the Admin (read-only)",
        (WebLinkScope::Own, _) => "Your own links, which win over the Admin's",
    }
}

fn list_lines(
    out: &mut Vec<(WebLinkRef, WebLinkLine)>,
    server: &WebLinksServerView,
    scope: WebLinkScope,
    list: &WebLinkListView,
    saving: bool,
) {
    let at = |id: Option<u64>| WebLinkRef {
        server: server.url.clone(),
        scope: Some(scope),
        id,
    };
    out.push((
        at(None),
        line(WebLinkKind::Heading, scope_title(scope, list.editable)),
    ));
    let matched = server
        .test
        .as_ref()
        .and_then(|t| t.matched)
        .filter(|m| m.scope == scope)
        .map(|m| m.index);
    let focused = (scope == WebLinkScope::Own)
        .then_some(server.focused_own_row)
        .flatten();
    for (i, row) in list.rows.iter().enumerate() {
        out.push((
            at(Some(row.id)),
            WebLinkLine {
                prefix: row.prefix.clone(),
                url: row.url.clone(),
                prefix_error: row
                    .prefix_error
                    .as_ref()
                    .map(message_text)
                    .unwrap_or_default(),
                url_error: row.url_error.as_ref().map(message_text).unwrap_or_default(),
                editable: list.editable,
                matched: matched == Some(i),
                focus_url: focused == Some(row.id),
                ..line(WebLinkKind::Row, "")
            },
        ));
    }
    if list.editable {
        out.push((
            at(None),
            WebLinkLine {
                editable: true,
                prefix: list.new.prefix.clone(),
                url: list.new.url.clone(),
                ..line(WebLinkKind::AddForm, "")
            },
        ));
        // there even while it says nothing: a line that came and went would
        // move the ones after it under the keyboard
        out.push((
            at(None),
            WebLinkLine {
                saving,
                note: list.error.as_ref().map(message_text).unwrap_or_default(),
                ..line(WebLinkKind::Status, "")
            },
        ));
    }
}

/// What the Web links page says when it has no lines (nothing is configured
/// and no Server is signed in): what the links are for and what is missing.
/// Empty while there are lines or another page is open.
pub fn empty_note(view: &ViewState) -> String {
    // TODO(fluent)
    const FOR: &str = "Web links let you open a Hit in a browser: each maps a Published path \
        prefix to the address of a web file server that serves the same files.";
    if view.category != SettingsCategory::WebLinks || !lines(view).is_empty() {
        return String::new();
    }
    let missing = if view.servers.is_empty() {
        "No Server is set up. Add a Server under Account, in Servers, to manage its Web links."
    } else {
        "No Server is signed in: a guest has no Web links. Account > Servers lists them: sign in to one to manage its Web links."
    };
    format!("{FOR} {missing}")
}

/// The lines of every signed-in Server, in display order; none when the
/// viewer has no Web links (the Guest).
pub fn lines(view: &ViewState) -> Vec<(WebLinkRef, WebLinkLine)> {
    let Some(web_links) = &view.web_links else {
        return Vec::new();
    };
    if web_links.servers.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if view.category != SettingsCategory::WebLinks {
        return Vec::new();
    }
    for server in &web_links.servers {
        let own = |scope, id| WebLinkRef {
            server: server.url.clone(),
            scope,
            id,
        };
        out.push((own(None, None), line(WebLinkKind::Server, &server.url)));
        if server.loading {
            out.push((own(None, None), line(WebLinkKind::Loading, "")));
        }
        if let Some(error) = &server.load_error {
            out.push((
                own(None, None),
                WebLinkLine {
                    note: message_text(error),
                    ..line(WebLinkKind::LoadError, "")
                },
            ));
            continue;
        }
        if server.loading {
            continue;
        }
        for (scope, list) in [
            (WebLinkScope::Admin, &server.admin),
            (WebLinkScope::Own, &server.own),
        ] {
            let mark = view.mark(&SavedKey::WebLinks {
                server: server.url.clone(),
                scope,
            });
            let saving = mark == Some(SaveMark::Saving);
            list_lines(&mut out, server, scope, list, saving);
        }
        out.push((
            own(None, None),
            line(WebLinkKind::TestPath, &server.test_path),
        ));
        if let Some(test) = &server.test {
            let matched = test.matched.and_then(|m| {
                let list = match m.scope {
                    WebLinkScope::Admin => &server.admin,
                    WebLinkScope::Own => &server.own,
                };
                let row = list.rows.get(m.index)?;
                Some(format!(
                    "Matched {} link {}: {}",
                    match m.scope {
                        WebLinkScope::Admin => "the Admin's",
                        WebLinkScope::Own => "your own",
                    },
                    m.index + 1,
                    row.prefix
                ))
            });
            out.push((
                own(None, None),
                WebLinkLine {
                    note: matched.unwrap_or_default(),
                    ..line(
                        WebLinkKind::TestResult,
                        test.url.as_deref().unwrap_or("No web link for this path"),
                    )
                },
            ));
        }
    }
    out
}

/// The numbers rows go by in the window: a row's controls hand theirs back,
/// so that it is the row they belong to and not the line they are on. An id is
/// only unique within its list, so these are given out per Server, list and row.
#[derive(Default)]
pub struct RowKeys(Vec<WebLinkRef>);

impl RowKeys {
    pub fn key(&mut self, row: &WebLinkRef) -> i32 {
        let at = self.0.iter().position(|r| r == row).unwrap_or_else(|| {
            self.0.push(row.clone());
            self.0.len() - 1
        });
        i32::try_from(at).unwrap_or(-1)
    }

    /// The line of the row numbered `key`, when it is shown.
    pub fn row<'a>(
        &self,
        shown: &'a [(WebLinkRef, WebLinkLine)],
        key: i32,
    ) -> Option<&'a (WebLinkRef, WebLinkLine)> {
        let row = self.0.get(usize::try_from(key).ok()?)?;
        let is_row = |(r, l): &&(WebLinkRef, WebLinkLine)| r == row && l.kind == WebLinkKind::Row;
        shown.iter().find(is_row)
    }
}

/// The model event a control of `target` (with its current `shown` state)
/// stands for. A field edit that leaves the text as it is sends nothing, so
/// that a row the model has just rewritten does not echo.
pub fn event(target: &(WebLinkRef, WebLinkLine), act: WebLinkAct) -> Option<Ev> {
    let (r, shown) = target;
    let server = r.server.clone();
    match act {
        WebLinkAct::Retry => Some(Ev::WebLinksReloadRequested { server }),
        WebLinkAct::TestEdited(path) => {
            (path != shown.text).then_some(Ev::WebLinkTestPathEdited { server, path })
        }
        WebLinkAct::Typed { prefix, url } => (prefix != shown.prefix || url != shown.url)
            .then_some(Ev::WebLinkTyped {
                server,
                scope: r.scope?,
                id: r.id?,
                prefix,
                url,
            }),
        // the model knows whether anything is to be sent
        WebLinkAct::Commit { prefix, url } => Some(Ev::WebLinkEdited {
            server,
            scope: r.scope?,
            id: r.id?,
            prefix,
            url,
        }),
        WebLinkAct::Remove => Some(Ev::WebLinkRemoved {
            server,
            scope: r.scope?,
            id: r.id?,
        }),
        WebLinkAct::NewTyped { prefix, url } => (prefix != shown.prefix || url != shown.url)
            .then_some(Ev::WebLinkNewTyped {
                server,
                scope: r.scope?,
                prefix,
                url,
            }),
        WebLinkAct::Add { prefix, url } => {
            (!prefix.is_empty() || !url.is_empty()).then_some(Ev::WebLinkAdded {
                server,
                scope: r.scope?,
                prefix,
                url,
            })
        }
    }
}
