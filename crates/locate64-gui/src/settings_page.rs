//! The Settings window's category list, and which sections the open category
//! puts on the page. The model decides both (`ViewState::categories`,
//! `category`, `category_server`); this only turns them into rows and events.

use crate::format::message_text;
use crate::settings_admin_rows::{AdminKind, AdminLine, AdminRef};
use locate64_core::settings_window::{
    SettingsCategory, SettingsSection, SettingsWindowEvent as Ev, ViewState,
};

/// One entry of the list on the left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryRow {
    pub label: String,
    /// The category's one-line description; for a Server's category the
    /// Server it administers.
    pub note: String,
    pub server: Option<String>,
    pub selected: bool,
}

/// The categories of this viewer, in list order.
pub fn category_rows(view: &ViewState) -> Vec<CategoryRow> {
    view.categories
        .iter()
        .map(|c| CategoryRow {
            label: message_text(&c.label),
            note: c.server.clone().unwrap_or_else(|| message_text(&c.note)),
            server: c.server.clone(),
            selected: c.category == view.category && c.server == view.category_server,
        })
        .collect()
}

/// What choosing the row at `index` means.
pub fn category_event(view: &ViewState, index: usize) -> Option<Ev> {
    let c = view.categories.get(index)?;
    Some(match (&c.category, &c.server) {
        (SettingsCategory::Server, Some(server)) => Ev::ServerCategoryChosen {
            server: server.clone(),
        },
        (category, _) => Ev::CategoryChosen(*category),
    })
}

/// The open category holds `section`.
pub fn shows(view: &ViewState, section: SettingsSection) -> bool {
    view.categories
        .iter()
        .find(|c| c.category == view.category && c.server == view.category_server)
        .is_some_and(|c| c.sections.contains(&section))
}

/// `section` is open and, for a Server's category, belongs to `server`.
pub fn server_section_shown(view: &ViewState, section: SettingsSection, server: &str) -> bool {
    shows(view, section)
        && view
            .category_server
            .as_deref()
            .is_none_or(|open| open == server)
}

/// A line of the Server administration list is on the open page: the Public
/// URL and a Database's Update history are of its Server's category, as the
/// web has them, the rest (Databases, Global exclusions, Update, the form) of
/// Indexed folders.
pub fn admin_line_shown(view: &ViewState, at: &AdminRef, line: &AdminLine) -> bool {
    match line.kind {
        AdminKind::PublicUrl | AdminKind::History => {
            server_section_shown(view, SettingsSection::Admin, &at.server)
        }
        _ => shows(view, SettingsSection::ServerDatabases),
    }
}
