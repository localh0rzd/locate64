//! The Servers section's per-Database sync options as flat lines (one list
//! for every signed-in Server): the Databases with their Export size and the
//! toggles "keep a Synced index", "include Folded names" and "sync
//! automatically". The window decides nothing: which Databases are listed,
//! which toggles are shown or enabled, and the question when "keep" is turned off come from the
//! model's view; a control becomes a model event.

use crate::format::message_text;
use crate::settings_prompt::Answer;
use locate64_core::settings_window::{SettingsWindowEvent as Ev, SyncOption, ViewState};

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncKind {
    /// A Server's title with its Refresh.
    Server = 0,
    /// A Database with its Export size and toggles.
    Database = 1,
    /// Why the Databases could not be listed.
    Error = 2,
    /// "Loading..." while they are fetched.
    Loading = 3,
}

/// What a line stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncRef {
    /// The Server's base URL.
    pub server: String,
    /// The Database; `None` on the Server's own lines.
    pub database: Option<String>,
}

/// The text and state of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncLine {
    pub kind: SyncKind,
    /// The Server's URL or the Database's name.
    pub text: String,
    /// The Export size; empty when the Server did not say.
    pub size: String,
    /// The error text.
    pub error: String,
    pub keep: bool,
    /// "Include Folded names" is offered.
    pub show_folded: bool,
    pub folded: bool,
    pub automatic: bool,
    /// The two options can be changed (the Synced index is kept).
    pub options_enabled: bool,
}

/// What a control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncAct {
    Keep(bool),
    Folded(bool),
    Automatic(bool),
    /// A Server's Refresh.
    Refresh,
}

fn line(kind: SyncKind, text: &str) -> SyncLine {
    SyncLine {
        kind,
        text: text.into(),
        size: String::new(),
        error: String::new(),
        keep: false,
        show_folded: false,
        folded: false,
        automatic: false,
        options_enabled: false,
    }
}

/// The lines of every signed-in Server, in display order.
pub fn lines(view: &ViewState) -> Vec<(SyncRef, SyncLine)> {
    let mut out = Vec::new();
    for server in &view.sync {
        let server_ref = |database: Option<&str>| SyncRef {
            server: server.url.clone(),
            database: database.map(str::to_string),
        };
        out.push((server_ref(None), line(SyncKind::Server, &server.url)));
        if server.loading {
            out.push((server_ref(None), line(SyncKind::Loading, "")));
        }
        if let Some(error) = &server.error {
            out.push((
                server_ref(None),
                SyncLine {
                    error: message_text(error),
                    ..line(SyncKind::Error, "")
                },
            ));
        }
        if let Some(error) = &server.deletion_error {
            out.push((
                server_ref(None),
                SyncLine {
                    error: message_text(error),
                    ..line(SyncKind::Error, "")
                },
            ));
        }
        for d in &server.databases {
            out.push((
                server_ref(Some(&d.name)),
                SyncLine {
                    size: d.export_size_text.clone(),
                    keep: d.keep,
                    show_folded: d.folded_names.is_some(),
                    folded: d.folded_names.unwrap_or(false),
                    automatic: d.automatic,
                    options_enabled: d.options_enabled,
                    ..line(SyncKind::Database, &d.name)
                },
            ));
        }
    }
    out
}

/// The model event a control stands for.
pub fn event(target: &SyncRef, act: SyncAct) -> Option<Ev> {
    let server = target.server.clone();
    let toggle = |option, on| {
        Some(Ev::SyncOptionToggled {
            server: server.clone(),
            database: target.database.clone()?,
            option,
            on,
        })
    };
    match act {
        SyncAct::Keep(on) => toggle(SyncOption::Keep, on),
        SyncAct::Folded(on) => toggle(SyncOption::FoldedNames, on),
        SyncAct::Automatic(on) => toggle(SyncOption::Automatic, on),
        SyncAct::Refresh => Some(Ev::SyncOptionsRequested { server }),
    }
}

/// The oldest question whether to stop keeping a Synced index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalPrompt {
    /// The Server's base URL.
    pub server: String,
    /// The Database's name.
    pub database: String,
    /// The question.
    pub text: String,
}

impl RemovalPrompt {
    /// The model event of the answer.
    pub fn answer(&self, answer: Answer) -> Ev {
        let (server, database) = (self.server.clone(), self.database.clone());
        if answer == Answer::Cancel {
            Ev::SyncIndexRemovalCancelled { server, database }
        } else {
            Ev::SyncIndexRemovalConfirmed {
                server,
                database,
                delete_index: answer == Answer::Alt,
            }
        }
    }
}

/// What the oldest such question says; `None` while there is none.
pub fn removal_prompt(view: &ViewState) -> Option<RemovalPrompt> {
    let d = view.pending_sync_index_removals.first()?;
    Some(RemovalPrompt {
        server: d.server.clone(),
        database: d.database.clone(),
        text: format!(
            "Stop keeping a Synced index of {} from {} on this computer?",
            d.database, d.server
        ),
    })
}
