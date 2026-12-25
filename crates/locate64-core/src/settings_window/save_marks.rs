//! "Saved" and "Saving" marks (spec `settings-save`, "Saving"): all of them
//! are held here, and a host draws them all the same way.
//!
//! [`ViewState::marks`](super::ViewState::marks) maps the id of a
//! [`SavedKey`] to its [`SaveMark`]. A key with no entry shows nothing.
//! `Saving` is a change that was sent and is not answered. `Saved` is one the
//! config file, the Server or the OS timer took. The model keeps no time: the
//! entry stays until the value changes again. A mark depends on no focus.
//!
//! The host's part: `seq` counts the saves. Keep, for the whole window, the
//! highest `seq` seen in any view, also of marks whose control is not drawn.
//! Show a `Saved` (and fade it after about 2 s) only when its `seq` is above
//! that. `seq` starts at 1 again with a new model, so forget the highest then.
//!
//! An id is the key's name and its parts, joined with `\n`
//! ([`SavedKey::id`]). Rows are named by the ids the view has for them, list
//! entries by their text.
//!
//! | Where | Id |
//! |---|---|
//! | Theme, language | `theme`, `language` |
//! | History limit, network thumbnail limit | `history-limit`, `network-limit` |
//! | Slow link | `slow-link` |
//! | A per-mount limit's row | `mount-limit`, mount |
//! | Database name, custom Transform id | `database-name` / `transform-id`, `DatabaseRowId` |
//! | Transform choice, one filesystem | `transform` / `one-filesystem`, `DatabaseRowId` |
//! | Scan path, Published path | `scan-path` / `published-path`, `RootRowId` |
//! | "Use global exclusions" | `root-global-exclude`, `RootRowId` |
//! | A Root's exclusion (its row) | `exclusion`, `RootRowId`, glob |
//! | `SavedKey::Field(FieldId::Exclude(..))` | has no id of its own: [`ViewState::mark`](super::ViewState::mark) looks up the row's `exclusion`; a TypeScript host uses `exclusion` |
//! | Global exclusions (the add field) | `global-exclusions` |
//! | Schedule | `schedule` |
//! | A Remap rule's row | `remap-rule`, server, from, to |
//! | A sync option's check box | `sync`, server, database, `keep` / `folded-names` / `automatic` |
//! | A Web link row | `web-link`, server, `admin` / `own`, `WebLinkRowView::id` |
//! | A Web link list (only `Saving`) | `web-links`, server, `admin` / `own` |
//! | Public URL, Guest access | `public-url` / `guest-access`, server |
//! | A User's disabled check box | `user-disabled`, server, name |
//! | A Server's Global exclusions (the add field) | `server-exclusions`, server |
//! | A Server Database's suggested Remap rules | `server-remap`, server, database |
//!
//! Slint: the Rust host reads [`ViewState::marks`](super::ViewState::marks)
//! under [`SavedKey::id`] and hands each control a `saving: bool` and a
//! `saved: bool`, the latter only for a moment (`SaveMarks` in locate64-gui).
//!
//! TypeScript: `view.marks[["scan-path", root.id].join("\n")]`.
//!
//! Not marked, because nothing that survives the save shows the change: a
//! removed row, the inline forms (Server Database, Access rule, Add User,
//! Reset password, folder wizard, Add Server) and the actions that act at once
//! (Update now, Sign in, revoke and so on). The `locate64://` handler toggle
//! has none either: its own report says what state it is in. A field of a new row is marked, the
//! row itself (Add Database, a picked Root) is not.

use super::{
    AdminAction, AdminCall, AdminFailure, AdminOutcome, CloseAnswer, DatabaseRowId, FieldId,
    GuestAccessAction, PublicUrlAction, RootRowId, ServerDatabaseAction, SettingsWindow,
    SettingsWindowEvent as Ev, SyncOption, TransformPreset, WebLinkScope, exclusions,
};
use std::collections::BTreeMap;

/// What a mark is next to. See the [module](self) for how hosts find one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SavedKey {
    /// The theme choice.
    Theme,
    /// The language choice.
    Language,
    /// A text field: Database name, custom Transform id, Scan path, Published
    /// path, History limit, network limit. An exclusion is [`Self::Exclusion`].
    Field(FieldId),
    /// The Transform choice of a Database.
    Transform(DatabaseRowId),
    /// "Stay on one filesystem".
    OneFilesystem(DatabaseRowId),
    /// An exclusion of a Root.
    Exclusion {
        /// The Root row.
        root: RootRowId,
        /// The glob.
        glob: String,
    },
    /// "Use global exclusions" of a Root.
    RootGlobalExclude(RootRowId),
    /// The Global exclusions block.
    GlobalExclusions,
    /// "Slow link".
    SlowLink,
    /// The per-mount limit of a mount.
    MountLimit(String),
    /// The schedule.
    Schedule,
    /// A Remap rule of a Server.
    RemapRule {
        /// The Server.
        server: String,
        /// The rule's prefix.
        from: String,
        /// The rule's target.
        to: String,
    },
    /// A sync option of a Server's Database.
    SyncOption {
        /// The Server.
        server: String,
        /// The Database.
        database: String,
        /// The check box.
        option: SyncOption,
    },
    /// A Web link row.
    WebLink {
        /// The Server.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// `WebLinkRowView::id`.
        id: u64,
    },
    /// A Web link list: a store is on its way (a removal too).
    WebLinks {
        /// The Server.
        server: String,
        /// The list.
        scope: WebLinkScope,
    },
    /// A Server's Public URL.
    PublicUrl {
        /// The Server.
        server: String,
    },
    /// A Server's Guest access switch.
    GuestAccess {
        /// The Server.
        server: String,
    },
    /// A User's disabled check box.
    UserDisabled {
        /// The Server.
        server: String,
        /// The User.
        name: String,
    },
    /// A Server's Global exclusions.
    ServerExclusions {
        /// The Server.
        server: String,
    },
    /// The suggested Remap rules of a Server's Database.
    ServerRemap {
        /// The Server.
        server: String,
        /// The Database.
        database: String,
    },
}

impl SavedKey {
    /// The key of [`ViewState::marks`](super::ViewState::marks).
    pub fn id(&self) -> String {
        let scope = |s: &WebLinkScope| match s {
            WebLinkScope::Admin => "admin",
            WebLinkScope::Own => "own",
        };
        let row = |name: &str, id: u32| format!("{name}\n{id}");
        match self {
            SavedKey::Theme => "theme".into(),
            SavedKey::Language => "language".into(),
            SavedKey::Field(field) => match field {
                FieldId::DatabaseName(r) => row("database-name", r.0),
                FieldId::TransformId(r) => row("transform-id", r.0),
                FieldId::ScanPath(r) => row("scan-path", r.0),
                FieldId::PublishedPath(r) => row("published-path", r.0),
                // no mark is kept under it: see `ViewState::mark`
                FieldId::Exclude(r, i) => {
                    debug_assert!(false, "an exclusion is marked as `SavedKey::Exclusion`");
                    format!("exclude\n{}\n{i}", r.0)
                }
                FieldId::HistoryLimit => "history-limit".into(),
                FieldId::NetworkLimit => "network-limit".into(),
            },
            SavedKey::Transform(r) => row("transform", r.0),
            SavedKey::OneFilesystem(r) => row("one-filesystem", r.0),
            SavedKey::Exclusion { root, glob } => format!("exclusion\n{}\n{glob}", root.0),
            SavedKey::RootGlobalExclude(r) => row("root-global-exclude", r.0),
            SavedKey::GlobalExclusions => "global-exclusions".into(),
            SavedKey::SlowLink => "slow-link".into(),
            SavedKey::MountLimit(mount) => format!("mount-limit\n{mount}"),
            SavedKey::Schedule => "schedule".into(),
            SavedKey::RemapRule { server, from, to } => {
                format!("remap-rule\n{server}\n{from}\n{to}")
            }
            SavedKey::SyncOption {
                server,
                database,
                option,
            } => {
                let option = match option {
                    SyncOption::Keep => "keep",
                    SyncOption::FoldedNames => "folded-names",
                    SyncOption::Automatic => "automatic",
                };
                format!("sync\n{server}\n{database}\n{option}")
            }
            SavedKey::WebLink {
                server,
                scope: s,
                id,
            } => format!("web-link\n{server}\n{}\n{id}", scope(s)),
            SavedKey::WebLinks { server, scope: s } => {
                format!("web-links\n{server}\n{}", scope(s))
            }
            SavedKey::PublicUrl { server } => format!("public-url\n{server}"),
            SavedKey::GuestAccess { server } => format!("guest-access\n{server}"),
            SavedKey::UserDisabled { server, name } => format!("user-disabled\n{server}\n{name}"),
            SavedKey::ServerExclusions { server } => format!("server-exclusions\n{server}"),
            SavedKey::ServerRemap { server, database } => {
                format!("server-remap\n{server}\n{database}")
            }
        }
    }
}

/// What to draw next to a field, check box, choice or row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
#[cfg_attr(feature = "json", serde(tag = "state", rename_all = "lowercase"))]
pub enum SaveMark {
    /// Sent, not answered.
    Saving,
    /// Taken. `seq` is new for every save.
    Saved {
        /// Counts the saves.
        seq: u64,
    },
}

/// A value kept in the config document, as the window has it.
struct Value {
    /// What the control shows.
    edited: String,
    /// What the newest write (or the file) has of it.
    written: Option<String>,
    /// The control holds text that is not committed.
    typed: bool,
}

impl Value {
    fn same(value: String) -> Value {
        Value {
            written: Some(value.clone()),
            edited: value,
            typed: false,
        }
    }
}

struct Saved {
    seq: u64,
    /// What was saved, to drop the mark once it is not what is there.
    value: Option<String>,
}

#[derive(Default)]
pub(super) struct Marks {
    seq: u64,
    /// Changes of the config the user made that no write has landed with.
    waiting: BTreeMap<SavedKey, String>,
    /// What each write in flight has of `waiting`.
    carried: BTreeMap<u64, Vec<(SavedKey, String)>>,
    last_write: u64,
    saved: BTreeMap<SavedKey, Saved>,
    /// Server calls that are not answered and have a mark.
    calls: Vec<(String, AdminCall, SavedKey)>,
}

impl Marks {
    pub(super) fn saved(&mut self, key: SavedKey, value: Option<String>) {
        self.seq += 1;
        self.saved.insert(
            key,
            Saved {
                seq: self.seq,
                value,
            },
        );
    }

    /// The write `id` is in the file.
    pub(super) fn landed(&mut self, id: u64) {
        for (key, value) in self.carried.remove(&id).unwrap_or_default() {
            if self.waiting.get(&key) == Some(&value) {
                self.waiting.remove(&key);
                self.saved(key, Some(value));
            }
        }
    }

    pub(super) fn call_sent(&mut self, server: &str, action: &AdminAction) {
        if let Some(key) = call_key(server, action) {
            self.saved.remove(&key);
            self.calls.push((server.to_string(), action.call(), key));
        }
    }

    pub(super) fn call_answered(
        &mut self,
        server: &str,
        call: &AdminCall,
        result: &Result<AdminOutcome, AdminFailure>,
    ) {
        let Some(i) = self
            .calls
            .iter()
            .position(|(s, c, _)| s == server && c == call)
        else {
            return;
        };
        let (_, _, key) = self.calls.remove(i);
        if !matches!(
            result,
            Ok(AdminOutcome::Done
                | AdminOutcome::GuestAccess { .. }
                | AdminOutcome::PublicUrl { .. }
                | AdminOutcome::ServerExclusions(_))
        ) {
            self.saved.remove(&key);
        } else if !self.calls.iter().any(|(_, _, k)| *k == key) {
            // a later change of the same control decides for it
            self.saved(key, None);
        }
    }

    /// The calls open to the Server get no answer.
    pub(super) fn calls_lost(&mut self, server: &str) {
        self.calls.retain(|(s, _, _)| s != server);
    }

    /// There is no mark to keep true and none to come from a write.
    fn is_idle(&self) -> bool {
        self.waiting.is_empty()
            && self.carried.is_empty()
            && self.saved.is_empty()
            && self.calls.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.waiting.clear();
        self.carried.clear();
        self.saved.clear();
    }

    pub(super) fn view(
        &self,
        saving: impl IntoIterator<Item = SavedKey>,
    ) -> BTreeMap<String, SaveMark> {
        let mut marks: BTreeMap<String, SaveMark> = self
            .saved
            .iter()
            .map(|(key, s)| (key.id(), SaveMark::Saved { seq: s.seq }))
            .collect();
        for key in self.calls.iter().map(|(_, _, k)| k.clone()).chain(saving) {
            marks.insert(key.id(), SaveMark::Saving);
        }
        marks
    }
}

/// The mark of a Server call whose control stays.
fn call_key(server: &str, action: &AdminAction) -> Option<SavedKey> {
    let server = server.to_string();
    Some(match action {
        AdminAction::SetDisabled { name, .. } => SavedKey::UserDisabled {
            server,
            name: name.clone(),
        },
        AdminAction::GuestAccess(GuestAccessAction::Set { .. }) => SavedKey::GuestAccess { server },
        AdminAction::PublicUrl(PublicUrlAction::Set { .. }) => SavedKey::PublicUrl { server },
        AdminAction::Databases(ServerDatabaseAction::SetExclude(_)) => {
            SavedKey::ServerExclusions { server }
        }
        AdminAction::Databases(ServerDatabaseAction::SetRemapSuggestions { name, .. }) => {
            SavedKey::ServerRemap {
                server,
                database: name.clone(),
            }
        }
        _ => return None,
    })
}

/// Whether the event is the user committing a change of what the config file
/// (or the browser) keeps.
fn commits_change(event: &Ev) -> bool {
    matches!(
        event,
        Ev::ThemeChosen(_)
            | Ev::LanguageChosen(_)
            | Ev::HistoryLimitCommitted
            | Ev::ThumbnailSlowLinkToggled(_)
            | Ev::ThumbnailNetworkLimitCommitted
            | Ev::ThumbnailMountLimitSet { .. }
            | Ev::FieldCommitted { .. }
            | Ev::FieldMineKept { .. }
            | Ev::FooterPressed
            | Ev::CloseQuestionAnswered {
                answer: CloseAnswer::Save
            }
            | Ev::OneFilesystemSet { .. }
            | Ev::TransformChosen { .. }
            | Ev::FolderPicked { .. }
            | Ev::ExcludeAdded { .. }
            | Ev::ExcludePresetAdded { .. }
            | Ev::RootGlobalExcludeSet { .. }
            | Ev::GlobalExcludeAdded { .. }
            | Ev::GlobalExcludeRemoved { .. }
            | Ev::GlobalExcludePresetAdded
            | Ev::RemapRuleAdded { .. }
            | Ev::RemapRuleEdited { .. }
            | Ev::RemapRuleMoved { .. }
            | Ev::RemapRuleDraftConfirmed
            | Ev::RemapImportConfirmed { .. }
            | Ev::SyncOptionToggled { .. }
            | Ev::SyncIndexRemovalConfirmed { .. }
    )
}

/// What [`SettingsWindow::marks_before`] took before an event.
pub(super) struct Before {
    values: Option<BTreeMap<SavedKey, Value>>,
    /// The rule a move takes.
    moved: Option<SavedKey>,
    /// The one control of an event that changes more values than it.
    only: Option<SavedKey>,
    /// The window goes from closed to open.
    opening: bool,
    next_write_id: u64,
    closed: bool,
}

impl SettingsWindow {
    /// Every value the config document holds that has a mark.
    fn config_values(&self) -> BTreeMap<SavedKey, Value> {
        let mut values = BTreeMap::new();
        let stored = self.preferences.stored(&self.applied);
        values.insert(SavedKey::Theme, Value::same(format!("{:?}", stored.theme)));
        values.insert(
            SavedKey::Language,
            Value::same(format!("{:?}", stored.language)),
        );
        let limit = |field: FieldId, value: String| {
            let mut v = Value::same(value);
            v.typed = self.preferences.typed_limit(&field).is_some();
            (SavedKey::Field(field), v)
        };
        values.extend([limit(
            FieldId::HistoryLimit,
            format!("{:?}", stored.history_limit),
        )]);
        if self.preferences.has_thumbnails() {
            let t = super::thumbnail_settings(&self.applied);
            values.extend([limit(FieldId::NetworkLimit, t.network_limit_mb.to_string())]);
            values.insert(SavedKey::SlowLink, Value::same(t.slow_link.to_string()));
            for (mount, mb) in t.mount_limit_mb {
                values.insert(SavedKey::MountLimit(mount), Value::same(mb.to_string()));
            }
        }
        let mut global = Value::same(exclusions::read(&self.applied).join("\n"));
        global.typed = !self.global_add_text.is_empty();
        values.insert(SavedKey::GlobalExclusions, global);
        self.database_values(&mut values);
        for (server, rules) in self.remap_servers() {
            let typed = self.remap.typed_edits(&server, &rules);
            for (i, rule) in rules.iter().enumerate() {
                let mut v = Value::same(String::new());
                v.typed = typed.iter().any(|(at, _)| *at == i);
                let key = SavedKey::RemapRule {
                    server: server.clone(),
                    from: rule.from.clone(),
                    to: rule.to.clone(),
                };
                values.insert(key, v);
            }
        }
        for s in self.sync_view() {
            for d in s.databases {
                for (option, on) in [
                    (SyncOption::Keep, Some(d.keep)),
                    (SyncOption::FoldedNames, d.folded_names),
                    (SyncOption::Automatic, Some(d.automatic)),
                ] {
                    if let Some(on) = on {
                        let key = SavedKey::SyncOption {
                            server: s.url.clone(),
                            database: d.name.clone(),
                            option,
                        };
                        values.insert(key, Value::same(on.to_string()));
                    }
                }
            }
        }
        values
    }

    fn database_values(&self, values: &mut BTreeMap<SavedKey, Value>) {
        let mut put = |key: SavedKey, edited: String, written: Option<String>, typed: bool| {
            values.insert(
                key,
                Value {
                    edited,
                    written,
                    typed,
                },
            );
        };
        let custom = |s: &super::DbSettings| match s.transform {
            TransformPreset::Custom => s.transform_id.clone(),
            _ => String::new(),
        };
        for d in self.databases.iter().filter(|d| d.live()) {
            let written = d.applied.as_ref();
            let settings = written.map(|a| &a.settings);
            put(
                SavedKey::Field(FieldId::DatabaseName(d.id)),
                d.state.name.clone(),
                settings.map(|s| s.name.clone()),
                self.typing.contains_key(&FieldId::DatabaseName(d.id)),
            );
            put(
                SavedKey::Field(FieldId::TransformId(d.id)),
                custom(&d.state),
                settings.map(custom),
                self.typing.contains_key(&FieldId::TransformId(d.id)),
            );
            put(
                SavedKey::Transform(d.id),
                format!("{:?}", d.state.transform),
                settings.map(|s| format!("{:?}", s.transform)),
                false,
            );
            put(
                SavedKey::OneFilesystem(d.id),
                d.state.one_filesystem.to_string(),
                settings.map(|s| s.one_filesystem.to_string()),
                false,
            );
            for r in &d.roots {
                let base = r
                    .applied_index
                    .and_then(|i| written.and_then(|a| a.roots.get(i)));
                put(
                    SavedKey::Field(FieldId::ScanPath(r.id)),
                    r.state.scan_path.clone(),
                    base.map(|b| b.scan_path.clone()),
                    self.typing.contains_key(&FieldId::ScanPath(r.id)),
                );
                put(
                    SavedKey::Field(FieldId::PublishedPath(r.id)),
                    r.state.published_in_config().unwrap_or_default().into(),
                    base.map(|b| b.published_in_config().unwrap_or_default().into()),
                    self.typing.contains_key(&FieldId::PublishedPath(r.id)),
                );
                put(
                    SavedKey::RootGlobalExclude(r.id),
                    r.state.global_exclude.to_string(),
                    base.map(|b| b.global_exclude.to_string()),
                    false,
                );
                for (i, glob) in r.state.exclude.iter().enumerate() {
                    let key = SavedKey::Exclusion {
                        root: r.id,
                        glob: glob.clone(),
                    };
                    let has = base.is_some_and(|b| b.exclude.contains(glob));
                    let typed = self.typing.contains_key(&FieldId::Exclude(r.id, i));
                    put(key, String::new(), has.then(String::new), typed);
                }
            }
        }
    }

    pub(super) fn marks_before(&self, event: &Ev) -> Before {
        let moved = match event {
            Ev::RemapRuleMoved {
                server,
                index,
                to_index,
            } if index != to_index => self
                .remap_rules(server)
                .and_then(|r| r.get(*index).cloned())
                .map(|r| SavedKey::RemapRule {
                    server: server.clone(),
                    from: r.from,
                    to: r.to,
                }),
            _ => None,
        };
        let only = match event {
            Ev::TransformChosen { database, .. } => Some(SavedKey::Transform(*database)),
            Ev::SyncOptionToggled {
                server,
                database,
                option,
                ..
            } => Some(SavedKey::SyncOption {
                server: server.clone(),
                database: database.clone(),
                option: *option,
            }),
            Ev::SyncIndexRemovalConfirmed {
                server, database, ..
            } => Some(SavedKey::SyncOption {
                server: server.clone(),
                database: database.clone(),
                option: SyncOption::Keep,
            }),
            _ => None,
        };
        let opens = matches!(
            event,
            Ev::SettingsOpened { .. } | Ev::CategoryChosen(_) | Ev::WindowStateRestored { .. }
        );
        Before {
            values: commits_change(event).then(|| self.config_values()),
            moved,
            only,
            opening: opens && !self.dialog_open,
            next_write_id: self.next_write_id,
            closed: matches!(event, Ev::SettingsClosed),
        }
    }

    pub(super) fn marks_after(&mut self, before: Before) {
        if before.closed {
            self.marks.clear();
        }
        // what was saved for a window that has gone since is no news
        if before.opening {
            self.marks.saved.clear();
        }
        if before.values.is_none() && self.marks.is_idle() {
            return;
        }
        let now = self.config_values();
        if let Some(old) = &before.values {
            let mut changed: Vec<(SavedKey, String)> = now
                .iter()
                .filter(|(key, v)| match old.get(key) {
                    Some(o) => o.edited != v.edited,
                    // a new entry of a list is a change, a new row is not
                    None => matches!(
                        key,
                        SavedKey::Exclusion { .. }
                            | SavedKey::MountLimit(_)
                            | SavedKey::RemapRule { .. }
                    ),
                })
                .map(|(key, v)| (key.clone(), v.edited.clone()))
                .collect();
            if let Some(key) = before.moved
                && (self.remap.is_web() || self.next_write_id > before.next_write_id)
            {
                changed.push((key, String::new()));
            }
            if let Some(only) = &before.only {
                changed.retain(|(key, _)| key == only);
            }
            for (key, value) in changed {
                self.marks.saved.remove(&key);
                // the browser keeps these: nothing answers
                let browser = match key {
                    SavedKey::Theme | SavedKey::Language => self.web,
                    SavedKey::Field(FieldId::HistoryLimit) => self.web,
                    SavedKey::RemapRule { .. } => self.remap.is_web(),
                    _ => false,
                };
                if browser {
                    self.marks.saved(key, Some(value));
                } else if !self.web {
                    self.marks.waiting.insert(key, value);
                }
            }
        }
        if let Some(id) = self.pending_writes.last().map(|w| w.id)
            && id > self.marks.last_write
        {
            self.marks.last_write = id;
            let carried = self
                .marks
                .waiting
                .iter()
                .filter(|(key, value)| {
                    now.get(key).and_then(|v| v.written.as_ref()) == Some(*value)
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            self.marks.carried.insert(id, carried);
        }
        self.settle_marks(&now);
    }

    /// Drops what is not true anymore.
    fn settle_marks(&mut self, now: &BTreeMap<SavedKey, Value>) {
        let owed = !self.pending_writes.is_empty() || self.write_error.is_some();
        let pending = &self.pending_writes;
        let marks = &mut self.marks;
        marks
            .carried
            .retain(|id, _| pending.iter().any(|w| w.id == *id));
        // a value that is written and that no write of ours is bringing got
        // there some other way
        marks.waiting.retain(|key, value| {
            now.get(key)
                .is_some_and(|v| v.edited == *value && (owed || v.written.as_ref() != Some(value)))
        });
        let mut saved = std::mem::take(&mut self.marks.saved);
        saved.retain(|key, s| match key {
            SavedKey::Schedule => !self.schedule.is_typed() && !self.schedule.changing(),
            SavedKey::WebLink { server, scope, id } => {
                self.web_links.saved_text(server, *scope, *id) == s.value
            }
            SavedKey::PublicUrl { server } => {
                self.admin.is_admin_of(server) && !self.admin.public_url_typed(server)
            }
            SavedKey::ServerExclusions { server } => {
                self.admin.is_admin_of(server)
                    && !self.admin.pending_exclusions().any(|u| u == *server)
            }
            SavedKey::GuestAccess { server } | SavedKey::UserDisabled { server, .. } => {
                self.admin.is_admin_of(server)
            }
            SavedKey::ServerRemap { server, database } => {
                self.admin.is_admin_of(server)
                    && !self.admin.remap_suggestions_pending(server, database)
            }
            SavedKey::WebLinks { .. } => false,
            _ => now.get(key).is_some_and(|v| {
                !v.typed && Some(&v.edited) == s.value.as_ref() && v.written == s.value
            }),
        });
        self.marks.saved = saved;
        let admin = &self.admin;
        self.marks
            .calls
            .retain(|(server, _, _)| admin.is_admin_of(server));
    }

    pub(super) fn marks_view(&self) -> BTreeMap<String, SaveMark> {
        let mut saving = self.web_links.saving_marks();
        if self.schedule.changing() {
            saving.push(SavedKey::Schedule);
        }
        self.marks.view(saving)
    }
}
