//! The add-folder wizard of the Settings window as plain page data. The model
//! (`ViewState::folder_wizard`) decides the step, what is valid, why Next or
//! Finish is disabled and what every error says; this only words it and maps
//! a choice from a list back to the model's event.

use crate::format::message_text;
use locate64_core::settings_window::{
    FolderWizardStep, FolderWizardView, Message, MessageArg, SettingsWindowEvent as Ev, SkipPreset,
    SourceChoice, ViewState,
};

/// One part of the path above the folder shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub name: String,
    pub path: String,
}

/// A subfolder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderRow {
    pub name: String,
    /// "symlink", "hidden", both or neither.
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderPage {
    /// The folder chosen, empty before one is.
    pub path: String,
    pub loading: bool,
    pub error: String,
    pub crumbs: Vec<Crumb>,
    pub can_up: bool,
    pub entries: Vec<FolderRow>,
    pub truncated: String,
    pub server_error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WherePage {
    /// The Server's Databases, then "New Database".
    pub choices: Vec<String>,
    pub choice: usize,
    pub locked: bool,
    pub new_name: String,
    pub new_name_error: String,
    pub published: String,
    pub published_error: String,
    pub example: String,
    pub server_error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkipPage {
    /// Each preset's name and whether it is on.
    pub presets: Vec<(String, bool)>,
    pub patterns: Vec<String>,
    pub add_text: String,
    pub add_error: String,
    pub sample: Vec<String>,
    pub sample_note: String,
    pub server_error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPage {
    pub prefix: String,
    pub url: String,
    pub prefix_error: String,
    pub url_error: String,
    pub note: String,
    pub server_error: String,
}

/// Everything the wizard window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WizardPage {
    pub title: String,
    pub server: String,
    /// 0 Folder, 1 Where it shows, 2 What to skip, 3 Web link.
    pub step: usize,
    pub steps: Vec<String>,
    pub can_back: bool,
    pub can_next: bool,
    pub can_finish: bool,
    pub finishing: bool,
    /// Why Next (or Finish) is disabled.
    pub reason: String,
    pub error: String,
    pub folder: FolderPage,
    pub where_it_shows: WherePage,
    pub skip: SkipPage,
    pub link: LinkPage,
}

/// The words of a message without arguments.
fn word(id: &'static str) -> String {
    message_text(&Message::plain(id))
}

fn text(m: &Option<Message>) -> String {
    m.as_ref().map(message_text).unwrap_or_default()
}

/// The page of the open wizard; `None` while it is closed.
pub fn page(view: &ViewState) -> Option<WizardPage> {
    let w: &FolderWizardView = view.folder_wizard.as_ref()?;
    let step = match w.step {
        FolderWizardStep::Folder => 0,
        FolderWizardStep::WhereItShows => 1,
        FolderWizardStep::WhatToSkip => 2,
        FolderWizardStep::WebLink => 3,
    };
    let f = &w.folder;
    let s = &w.where_it_shows;
    let k = &w.what_to_skip;
    let l = &w.web_link;
    let mut choices = s.databases.clone();
    choices.push(word("settings-wizard-new-database"));
    let choice = match &s.source {
        SourceChoice::Existing(name) => s
            .databases
            .iter()
            .position(|d| d == name)
            .unwrap_or(choices.len() - 1),
        SourceChoice::New => choices.len() - 1,
    };
    Some(WizardPage {
        title: word(if w.editing.is_some() {
            "settings-wizard-title-edit"
        } else {
            "settings-wizard-title-add"
        }),
        server: w.server.clone(),
        step,
        steps: [
            "settings-wizard-step-folder",
            "settings-wizard-step-where",
            "settings-wizard-step-skip",
            "settings-wizard-step-web-link",
        ]
        .map(word)
        .to_vec(),
        can_back: w.can_back,
        can_next: w.can_next,
        can_finish: w.can_finish,
        finishing: w.finishing,
        reason: text(&w.next_blocked.clone().or_else(|| w.finish_blocked.clone())),
        error: text(&w.error),
        folder: FolderPage {
            path: f.path.clone().unwrap_or_default(),
            loading: f.loading,
            error: text(&f.error),
            crumbs: f
                .breadcrumbs
                .iter()
                .map(|c| Crumb {
                    name: c.name.clone(),
                    path: c.path.clone(),
                })
                .collect(),
            can_up: f.parent.is_some(),
            entries: f
                .entries
                .iter()
                .map(|e| FolderRow {
                    name: e.name.clone(),
                    note: [
                        (e.symlink, "settings-wizard-entry-symlink"),
                        (e.hidden, "settings-wizard-entry-hidden"),
                    ]
                    .iter()
                    .filter(|(on, _)| *on)
                    .map(|(_, id)| word(id))
                    .collect::<Vec<_>>()
                    .join(", "),
                })
                .collect(),
            truncated: if f.truncated {
                word("settings-wizard-truncated")
            } else {
                String::new()
            },
            server_error: text(&f.server_error),
        },
        where_it_shows: WherePage {
            choices,
            choice,
            locked: s.source_locked,
            new_name: s.new_name.clone(),
            new_name_error: text(&s.new_name_error),
            published: s.published.clone(),
            published_error: text(&s.published_error),
            example: s.example_hit.clone(),
            server_error: text(&s.server_error),
        },
        skip: SkipPage {
            presets: k
                .presets
                .iter()
                .map(|p| (word(preset_id(p.preset)), p.on))
                .collect(),
            patterns: k.patterns.clone(),
            add_text: k.add_text.clone(),
            add_error: text(&k.add_error),
            sample: k.sample.clone(),
            sample_note: match k.sample_total {
                0 => String::new(),
                n => message_text(&Message {
                    id: "settings-wizard-sample-skipped",
                    args: vec![("count", MessageArg::Number(n as u64))],
                }),
            },
            server_error: text(&k.server_error),
        },
        link: LinkPage {
            prefix: l.prefix.clone(),
            url: l.url.clone(),
            prefix_error: text(&l.prefix_error),
            url_error: text(&l.url_error),
            note: if l.replaces {
                word("settings-wizard-link-replaces")
            } else {
                String::new()
            },
            server_error: text(&l.server_error),
        },
    })
}

fn preset_id(p: SkipPreset) -> &'static str {
    match p {
        SkipPreset::Git => "settings-wizard-preset-git",
        SkipPreset::NodeModules => "settings-wizard-preset-node-modules",
        SkipPreset::Caches => "settings-wizard-preset-caches",
        SkipPreset::Thumbnails => "settings-wizard-preset-thumbnails",
    }
}

/// The Source choice at `index` of `WherePage::choices`.
pub fn source_event(view: &ViewState, index: usize) -> Option<Ev> {
    let databases = &view.folder_wizard.as_ref()?.where_it_shows.databases;
    let source = match index.cmp(&databases.len()) {
        std::cmp::Ordering::Less => SourceChoice::Existing(databases[index].clone()),
        std::cmp::Ordering::Equal => SourceChoice::New,
        std::cmp::Ordering::Greater => return None,
    };
    Some(Ev::FolderWizardSourceChosen { source })
}

/// The preset at `index` of `SkipPage::presets` was switched.
pub fn preset_event(view: &ViewState, index: usize) -> Option<Ev> {
    let preset = view
        .folder_wizard
        .as_ref()?
        .what_to_skip
        .presets
        .get(index)?
        .preset;
    Some(Ev::FolderWizardPresetToggled { preset })
}
