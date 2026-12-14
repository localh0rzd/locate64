//! The Add Server dialog as plain texts and flags: the model's `add_server`
//! view and its sign-in state, turned into what the dialog shows. No window
//! code; the model decides the step, the offers and what ends the dialog.

use crate::format::{message_text, sign_in_button_text};
use crate::settings_prefs_rows::sso_waiting_text;
use locate64_core::settings_window::{AddServerStep, SettingsWindowEvent as Ev, ViewState};

/// What the dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddServerPage {
    /// 0: the URL, 1: connecting, 2: the offers, 3: the Server cannot be reached.
    pub step: i32,
    /// What the URL field holds.
    pub url_text: String,
    pub url_error: String,
    /// The Server steps one to three are about.
    pub server: String,
    /// Why the Server cannot be reached.
    pub reason: String,
    pub password: bool,
    pub sso: bool,
    pub guest: bool,
    pub sign_in_error: String,
    pub token_note: String,
    /// A sign-in is under way.
    pub signing_in: bool,
    pub sso_waiting: bool,
    pub waiting_text: String,
    pub sign_in_label: String,
}

/// The dialog's page while the model has it open.
pub fn page(view: &ViewState) -> Option<AddServerPage> {
    let a = &view.add_server;
    if !a.open {
        return None;
    }
    let text = |m: &Option<locate64_core::settings_window::Message>| {
        m.as_ref().map(message_text).unwrap_or_default()
    };
    Some(AddServerPage {
        step: match a.step {
            AddServerStep::Url => 0,
            AddServerStep::Connecting => 1,
            AddServerStep::Offers => 2,
            AddServerStep::Unreachable => 3,
        },
        url_text: a.url_text.clone(),
        url_error: text(&view.server_url_error),
        server: a.url.clone(),
        reason: text(&a.reason),
        password: a.password,
        sso: a.sso,
        guest: a.guest,
        sign_in_error: text(&view.server_sign_in_error),
        token_note: text(&view.token_storage_note),
        signing_in: view.server_sign_in_pending || !view.sign_in_enabled,
        sso_waiting: view.server_sign_in_sso_pending,
        waiting_text: sso_waiting_text(view),
        sign_in_label: sign_in_button_text(view.server_sign_in_pending).into(),
    })
}

/// "Add Server\u{2026}" (no URL) or a guest Server's "Sign in" (its URL).
pub fn open_event(url: &str) -> Ev {
    Ev::AddServerOpened {
        url: (!url.is_empty()).then(|| url.to_string()),
    }
}

/// Connect, or Return in the URL field.
pub fn connect_event(url: String) -> Ev {
    Ev::ServerInfoRequested { url }
}
