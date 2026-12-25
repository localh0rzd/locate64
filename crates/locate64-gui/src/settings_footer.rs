//! The Settings window's footer and close question, and the inline forms it closes with them.

use locate64_core::settings_window::{
    FooterButton, SettingsWindow, SettingsWindowEvent as Ev, ViewState,
};

use crate::format::message_text;
use crate::settings_access_rows::AccessUi;
use crate::settings_admin_rows::AdminUi;

/// What the footer shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footer {
    pub label: String,
    /// Something is pending: the button is Save, in the accent colour.
    pub save: bool,
    /// "Saving, then closing…"; empty otherwise.
    pub status: String,
}

pub fn footer(view: &ViewState) -> Footer {
    let save = view.footer.button == FooterButton::Save;
    Footer {
        label: if save { "Save" } else { "Close" }.into(),
        save,
        status: view
            .footer
            .saving
            .as_ref()
            .map(message_text)
            .unwrap_or_default(),
    }
}

/// A commit a field makes because it lost the keyboard to the close question
/// (the Settings window is not the active one while the dialog is): it must not
/// reach the model, or Discard would find the text written already. What was
/// typed stays pending.
pub fn held_back(view: &ViewState, event: &Ev) -> bool {
    view.close_question.is_some()
        && matches!(
            event,
            Ev::FieldCommitted { .. }
                | Ev::HistoryLimitCommitted
                | Ev::ThumbnailNetworkLimitCommitted
                | Ev::ThumbnailMountLimitSet { .. }
                | Ev::ScheduleSetRequested { .. }
                | Ev::AdminPublicUrlSet { .. }
                | Ev::WebLinkEdited { .. }
                | Ev::RemapRuleEdited { .. }
        )
}

/// Keeps the inline forms (Server Database, Access rule), which the window
/// holds, and the model in step: a form the model dropped closes, and every
/// change of one is reported. Called after each event and each edit.
pub fn sync_forms(model: &mut SettingsWindow, admin: &mut AdminUi, access: &mut AccessUi) {
    let view = model.view();
    admin.settle_form(&view);
    access.settle_forms(&view);
    let mut reports: Vec<Ev> = admin.form_report().into_iter().collect();
    reports.extend(access.form_reports(&view));
    for event in reports {
        model.send(event);
    }
}
