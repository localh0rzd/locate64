//! The settings model: all Settings-window behaviour, free of I/O and UI.
//!
//! Same shape as the search-window model: the host feeds it
//! [`SettingsWindowEvent`]s, reads the [`ViewState`] and drains [`SettingsWindowCommand`]s.
//! Edits go to a format-preserving TOML document so that comments, key order
//! and unknown keys survive; validation is the core [`Config`] module's.

pub use crate::message::{Message, MessageArg};
use crate::{Config, ConfigError};
use toml_edit::{DocumentMut, Item};

/// Platform inputs. Empty for now; later issues add native/web, Admin, etc.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Platform {}

/// Opaque identity of a Database row, stable across edits and Applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DatabaseRowId(u32);

/// A field the user can edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldId {
    /// The name of a Database row.
    DatabaseName(DatabaseRowId),
}

/// Something that happened, reported by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsWindowEvent {
    /// A field was edited to a new value.
    FieldEdited {
        /// The field.
        field: FieldId,
        /// Its new value.
        value: String,
    },
    /// Apply the edits.
    Apply,
    /// Discard the edits since the last Apply.
    Cancel,
}

/// A side effect the host should perform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsWindowCommand {
    /// Write the config file (atomically) with this document.
    WriteConfig {
        /// The whole TOML document.
        text: String,
    },
}

/// One Database row of the Databases section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatabaseView {
    /// The row's identity, for edits.
    pub id: DatabaseRowId,
    /// The name as currently edited.
    pub name: String,
    /// What is wrong with this Database, if anything.
    pub error: Option<Message>,
}

/// Everything a UI renders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewState {
    /// Databases in config-file order.
    pub databases: Vec<DatabaseView>,
    /// Problems with the document as a whole.
    pub form_errors: Vec<Message>,
    /// Whether there are edits not yet applied.
    pub dirty: bool,
    /// Whether Apply would do something (dirty and valid).
    pub apply_enabled: bool,
}

struct DatabaseDraft {
    id: DatabaseRowId,
    /// Name in the last applied document.
    applied: String,
    /// Name as edited.
    name: String,
}

/// The settings model.
pub struct SettingsWindow {
    applied: DocumentMut,
    databases: Vec<DatabaseDraft>,
    commands: Vec<SettingsWindowCommand>,
}

impl SettingsWindow {
    /// A model over the config document `config_text`.
    pub fn new(config_text: &str, _platform: Platform) -> Result<SettingsWindow, ConfigError> {
        let applied: DocumentMut = config_text
            .parse()
            .map_err(|e: toml_edit::TomlError| ConfigError::Syntax(e.to_string()))?;
        let databases = database_names(&applied)
            .into_iter()
            .zip(0u32..)
            .map(|(n, i)| DatabaseDraft {
                id: DatabaseRowId(i),
                applied: n.clone(),
                name: n,
            })
            .collect();
        Ok(SettingsWindow {
            applied,
            databases,
            commands: Vec::new(),
        })
    }

    /// Feeds one event to the model.
    pub fn send(&mut self, event: SettingsWindowEvent) {
        match event {
            SettingsWindowEvent::FieldEdited {
                field: FieldId::DatabaseName(row),
                value,
            } => {
                if let Some(d) = self.databases.iter_mut().find(|d| d.id == row) {
                    d.name = value;
                }
            }
            SettingsWindowEvent::Apply => {
                let doc = self.edited_document();
                let problems = self.validate(&doc);
                if !self.dirty() || problems.any() {
                    return;
                }
                self.commands.push(SettingsWindowCommand::WriteConfig {
                    text: doc.to_string(),
                });
                self.applied = doc;
                for d in &mut self.databases {
                    d.applied = d.name.clone();
                }
            }
            SettingsWindowEvent::Cancel => {
                for d in &mut self.databases {
                    d.name = d.applied.clone();
                }
            }
        }
    }

    /// Takes the side effects queued since the last call.
    pub fn drain_commands(&mut self) -> Vec<SettingsWindowCommand> {
        std::mem::take(&mut self.commands)
    }

    /// The current view state.
    pub fn view(&self) -> ViewState {
        let problems = self.validate(&self.edited_document());
        let apply_enabled = self.dirty() && !problems.any();
        ViewState {
            databases: self
                .databases
                .iter()
                .zip(problems.per_database)
                .map(|(d, error)| DatabaseView {
                    id: d.id,
                    name: d.name.clone(),
                    error,
                })
                .collect(),
            form_errors: problems.form,
            dirty: self.dirty(),
            apply_enabled,
        }
    }

    fn dirty(&self) -> bool {
        self.databases.iter().any(|d| d.name != d.applied)
    }

    /// The applied document with the edits made. Rows whose edited name is
    /// shared with another row are left out: they cannot coexist in a TOML
    /// table, and [`Self::validate`] reports them separately.
    fn edited_document(&self) -> DocumentMut {
        let mut doc = self.applied.clone();
        let kept: Vec<&DatabaseDraft> = self
            .databases
            .iter()
            .filter(|d| !self.is_duplicate(d))
            .collect();
        rename_databases(&mut doc, &self.databases, &kept);
        doc
    }

    fn is_duplicate(&self, d: &DatabaseDraft) -> bool {
        self.databases
            .iter()
            .any(|o| o.id != d.id && o.name == d.name)
    }

    /// What is wrong with `doc` (from [`Self::edited_document`]).
    fn validate(&self, doc: &DocumentMut) -> Problems {
        let mut problems = Problems {
            per_database: vec![None; self.databases.len()],
            form: Vec::new(),
        };
        for (i, d) in self.databases.iter().enumerate() {
            if self.is_duplicate(d) {
                problems.per_database[i] = Some(Message {
                    id: "settings-error-duplicate-database-name",
                    args: vec![("name", MessageArg::Text(d.name.clone()))],
                });
            }
        }
        match Config::parse(&doc.to_string()) {
            Ok(_) => {}
            Err(ConfigError::Invalid {
                database, problem, ..
            }) => {
                if let Some(i) = self.databases.iter().position(|d| d.name == database) {
                    problems.per_database[i] = Some(config_problem(problem));
                }
            }
            Err(ConfigError::Syntax(msg)) => problems.form.push(config_problem(msg)),
        }
        problems
    }
}

struct Problems {
    per_database: Vec<Option<Message>>,
    form: Vec<Message>,
}

impl Problems {
    fn any(&self) -> bool {
        !self.form.is_empty() || self.per_database.iter().any(Option::is_some)
    }
}

/// A problem the core Config module reported, carried verbatim.
fn config_problem(problem: String) -> Message {
    Message {
        id: "settings-error-config-invalid",
        args: vec![("problem", MessageArg::Text(problem))],
    }
}

fn database_names(doc: &DocumentMut) -> Vec<String> {
    doc.get("databases")
        .and_then(Item::as_table_like)
        .map(|t| t.iter().map(|(k, _)| k.to_string()).collect())
        .unwrap_or_default()
}

/// Renames the Databases in one pass (so swaps work). Entries keep their
/// position and decoration; `kept` are the rows that stay in the table.
fn rename_databases(doc: &mut DocumentMut, all: &[DatabaseDraft], kept: &[&DatabaseDraft]) {
    let Some(table) = doc.get_mut("databases").and_then(Item::as_table_like_mut) else {
        return;
    };
    let mut entries = Vec::new();
    for d in all {
        if let Some(item) = table.remove(&d.applied)
            && kept.iter().any(|k| k.id == d.id)
        {
            entries.push((d.name.clone(), item));
        }
    }
    for (name, item) in entries {
        table.insert(&name, item);
    }
}
