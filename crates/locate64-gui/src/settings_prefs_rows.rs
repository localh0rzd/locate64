//! The Appearance, History and thumbnail parts of the Settings window as plain
//! texts, the controls' choices as model events, and the state of the
//! Add Server dialog's "Sign in with SSO" button. No window code: the Slint side
//! only shows these and forwards what the user does.

use crate::format::message_text;
use locate64_core::search_window::Language;
use locate64_core::settings_window::{Message, SettingsWindowEvent as Ev, Theme, ViewState};

/// What the theme chooser offers, in `Theme::ALL` order.
// TODO(fluent)
const THEME_LABELS: [&str; 3] = ["Follow the system", "Light", "Dark"];

/// The theme chooser's labels (fixed).
pub fn theme_labels() -> Vec<String> {
    THEME_LABELS.map(String::from).into()
}

/// The language chooser's labels (fixed): "Follow the system" first, then each language.
pub fn language_labels() -> Vec<String> {
    std::iter::once(LANGUAGE_FROM_OS_LABEL)
        .chain(Language::ALL.into_iter().map(language_label))
        .map(String::from)
        .collect()
}

/// The label of "no chosen language".
// TODO(fluent)
const LANGUAGE_FROM_OS_LABEL: &str = "Follow the system";

/// A language's name in itself.
fn language_label(language: Language) -> &'static str {
    match language {
        Language::En => "English",
        Language::De => "Deutsch",
    }
}

/// The thumbnail part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThumbnailsBlock {
    pub slow_link: bool,
    /// The default size limit for network mounts, as shown in its field.
    pub network_limit: String,
    pub network_error: String,
    /// The file's value of the network limit while it is in conflict.
    pub network_conflict: String,
    /// The per-mount limits as (mount, "N MB").
    pub mounts: Vec<(String, String)>,
    /// What the "add a per-mount limit" fields show.
    pub new_mount: String,
    pub new_limit: String,
    /// Why the last per-mount edit was refused.
    pub error: String,
}

/// Everything the three parts show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefsBlock {
    pub theme_choice: usize,
    pub language_choice: usize,
    /// What the History limit field shows.
    pub history_limit: String,
    pub history_error: String,
    /// The file's value of the History limit while it is in conflict.
    pub history_conflict: String,
    /// `None` where the platform has no native thumbnails.
    pub thumbnails: Option<ThumbnailsBlock>,
}

/// The prompt that confirms Clear History.
// TODO(fluent)
pub const CLEAR_HISTORY_PROMPT: &str = "Delete every Query in History?";

/// The parts of `view`.
pub fn block(view: &ViewState) -> PrefsBlock {
    let text = |m: &Option<Message>| m.as_ref().map(message_text).unwrap_or_default();
    let a = &view.appearance;
    let language_choice = if a.language_from_os {
        0
    } else {
        1 + Language::ALL
            .iter()
            .position(|l| *l == a.language)
            .unwrap_or(0)
    };
    PrefsBlock {
        theme_choice: Theme::ALL.iter().position(|t| *t == a.theme).unwrap_or(0),
        language_choice,
        history_limit: view.history.limit_text.clone(),
        history_error: text(&view.history.limit_error),
        history_conflict: view.history.limit_conflict.clone().unwrap_or_default(),
        thumbnails: view.thumbnails.as_ref().map(|t| ThumbnailsBlock {
            slow_link: t.slow_link,
            network_limit: t.network_limit_text.clone(),
            network_error: text(&t.network_limit_error),
            network_conflict: t.network_limit_conflict.clone().unwrap_or_default(),
            mounts: t
                .mounts
                .iter()
                .map(|m| (m.mount.clone(), format!("{} MB", m.limit_mb)))
                .collect(),
            new_mount: t.new_mount.clone(),
            new_limit: t.new_limit.clone(),
            error: text(&t.mount_error),
        }),
    }
}

/// The `index`th theme choice was picked.
pub fn theme_chosen(index: usize) -> Option<Ev> {
    Theme::ALL.get(index).map(|t| Ev::ThemeChosen(*t))
}

/// The `index`th language choice was picked (0 follows the system).
pub fn language_chosen(index: usize) -> Option<Ev> {
    match index {
        0 => Some(Ev::LanguageChosen(None)),
        i => Language::ALL
            .get(i - 1)
            .map(|l| Ev::LanguageChosen(Some(*l))),
    }
}

/// The answer to the Clear History confirmation.
pub fn clear_confirmed_event(confirmed: bool) -> Ev {
    if confirmed {
        Ev::HistoryClearConfirmed
    } else {
        Ev::HistoryClearCancelled
    }
}

/// "Waiting for the browser" while an SSO sign-in runs.
// TODO(fluent)
pub const SSO_WAITING_TEXT: &str = "Waiting for the browser\u{2026}";

/// The line next to the SSO button: the waiting text while the browser sign-in is under
/// way, empty otherwise (which also hides Cancel). Whether the button can be pressed is
/// `sign_in_enabled`, as for the password button.
pub fn sso_waiting_text(view: &ViewState) -> String {
    if view.server_sign_in_sso_pending {
        SSO_WAITING_TEXT.to_string()
    } else {
        String::new()
    }
}

/// "Sign in with SSO" for the URL in the form.
pub fn sso_start_event(url: String) -> Ev {
    Ev::SsoSignInSubmitted { url }
}

/// The user gave up waiting for the browser.
pub fn sso_cancel_event() -> Ev {
    Ev::SsoSignInCancelled
}
