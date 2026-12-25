//! The "Saved" and "Saving" marks of the Settings window. The model says what was saved and in
//! which order (`SaveMark::Saved { seq }`); it keeps no time. [`SaveMarks`] does: a save shows for
//! [`SHOWN`], once, also when the control it belongs to was not drawn then.

use crate::settings_admin_rows::{AdminRef, AdminRow};
use crate::settings_rows::{Line, RowRef};
use crate::settings_sync_rows::SyncRef;
use crate::settings_users_rows::{UserRef, UserRow};
use locate64_core::settings_window::{FieldId, SaveMark, SavedKey, SyncOption, ViewState};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// How long "✓ Saved" stays before it fades.
pub const SHOWN: Duration = Duration::from_secs(2);

/// What one control draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// "Saving…".
    pub saving: bool,
    /// "✓ Saved".
    pub saved: bool,
}

/// What the window remembers of the marks it has seen.
#[derive(Debug, Default)]
pub struct SaveMarks {
    /// The highest `seq` of any view.
    seen: u64,
    /// The saves on show, by mark id: their `seq` and until when.
    showing: BTreeMap<String, (u64, Instant)>,
    saving: BTreeSet<String>,
}

impl SaveMarks {
    /// Takes the marks of a view, all of them, drawn or not.
    pub fn observe(&mut self, marks: &BTreeMap<String, SaveMark>, now: Instant) {
        self.showing.retain(|id, (seq, until)| {
            *until > now && marks.get(id) == Some(&SaveMark::Saved { seq: *seq })
        });
        self.saving.clear();
        let mut highest = self.seen;
        for (id, mark) in marks {
            match *mark {
                SaveMark::Saving => {
                    self.saving.insert(id.clone());
                }
                SaveMark::Saved { seq } => {
                    if seq > self.seen {
                        self.showing.insert(id.clone(), (seq, now + SHOWN));
                        highest = highest.max(seq);
                    }
                }
            }
        }
        self.seen = highest;
    }

    /// The mark of a place that stands for the controls `keys`.
    pub fn draw(&self, keys: &[SavedKey]) -> Drawn {
        let ids: Vec<String> = keys.iter().map(SavedKey::id).collect();
        let saving = ids.iter().any(|id| self.saving.contains(id));
        Drawn {
            saving,
            saved: !saving && ids.iter().any(|id| self.showing.contains_key(id)),
        }
    }

    /// When the next mark on show is due to fade.
    pub fn next_expiry(&self) -> Option<Instant> {
        self.showing.values().map(|(_, until)| *until).min()
    }
}

/// The controls whose mark a line of the local Databases section draws.
pub fn local_line_keys(row: RowRef, line: &Line) -> Vec<SavedKey> {
    match row {
        RowRef::DatabaseName(d) => vec![SavedKey::Field(FieldId::DatabaseName(d))],
        RowRef::ScanPath(r) => vec![SavedKey::Field(FieldId::ScanPath(r))],
        RowRef::PublishedPath(r) => vec![SavedKey::Field(FieldId::PublishedPath(r))],
        RowRef::Exclude(root, _) => vec![SavedKey::Exclusion {
            root,
            glob: line.text.clone(),
        }],
        RowRef::Transform(d) => vec![
            SavedKey::Transform(d),
            SavedKey::Field(FieldId::TransformId(d)),
        ],
        RowRef::DatabaseTools(d) => vec![SavedKey::OneFilesystem(d)],
        RowRef::RootGlobal(r) => vec![SavedKey::RootGlobalExclude(r)],
        RowRef::GlobalHeader => vec![SavedKey::GlobalExclusions],
        RowRef::RootTools(_)
        | RowRef::GlobalPattern(_)
        | RowRef::GlobalTools
        | RowRef::UpdateTools(_) => Vec::new(),
    }
}

/// The controls whose mark a line of the Server administration lines draws.
pub fn admin_line_keys(at: &AdminRef) -> Vec<SavedKey> {
    let server = at.server.clone();
    match at.row {
        AdminRow::GlobalHeader => vec![SavedKey::ServerExclusions { server }],
        AdminRow::PublicUrl => vec![SavedKey::PublicUrl { server }],
        _ => Vec::new(),
    }
}

/// The controls whose mark a line of the Users part draws.
pub fn user_line_keys(at: &UserRef) -> Vec<SavedKey> {
    match &at.row {
        UserRow::User(name) => vec![SavedKey::UserDisabled {
            server: at.server.clone(),
            name: name.clone(),
        }],
        _ => Vec::new(),
    }
}

/// The controls whose mark a Database's sync line draws.
pub fn sync_line_keys(at: &SyncRef) -> Vec<SavedKey> {
    let Some(database) = &at.database else {
        return Vec::new();
    };
    [
        SyncOption::Keep,
        SyncOption::FoldedNames,
        SyncOption::Automatic,
    ]
    .into_iter()
    .map(|option| SavedKey::SyncOption {
        server: at.server.clone(),
        database: database.clone(),
        option,
    })
    .collect()
}

/// The Remap rule `index` of `server`, as its mark names it.
pub fn remap_rule_keys(view: &ViewState, server: &str, index: usize) -> Vec<SavedKey> {
    view.remap
        .servers
        .iter()
        .find(|s| s.url == server)
        .and_then(|s| s.rules.get(index))
        .map(|rule| SavedKey::RemapRule {
            server: server.to_string(),
            from: rule.from.clone(),
            to: rule.to.clone(),
        })
        .into_iter()
        .collect()
}
