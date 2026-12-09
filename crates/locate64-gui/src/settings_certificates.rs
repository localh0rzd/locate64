//! The certificate prompts of the Servers section. The window decides
//! nothing: whether a confirmation is pending, its fingerprint and whether a
//! Server's certificate changed come from the model's view; a button becomes
//! a model event.

use crate::format::{certificate_changed_text, certificate_prompt_text};
use locate64_core::settings_window::{CertificateChange, SettingsWindowEvent as Ev, ViewState};

/// The pending confirmation as the window shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptProps {
    /// The Server the prompt is about.
    pub url: String,
    /// The fingerprint it presented, as `AA:BB:..`.
    pub fingerprint: String,
    /// The explanation above the fingerprint.
    pub text: String,
}

/// The confirmation the model waits for, if any.
pub fn certificate_prompt(view: &ViewState) -> Option<PromptProps> {
    let p = view.pending_certificate.as_ref()?;
    Some(PromptProps {
        url: p.url.clone(),
        fingerprint: p.fingerprint.to_string(),
        text: certificate_prompt_text(&p.url),
    })
}

/// The warning on a Server whose certificate changed; empty when it did not.
pub fn changed_notice(change: Option<&CertificateChange>) -> String {
    change
        .map(|c| certificate_changed_text(&c.pinned.to_string(), &c.presented.to_string()))
        .unwrap_or_default()
}

/// "Trust": the user confirmed the fingerprint the prompt shows.
pub fn confirmed_event(view: &ViewState) -> Option<Ev> {
    let p = view.pending_certificate.as_ref()?;
    Some(Ev::TrustCertificateConfirmed {
        url: p.url.clone(),
        fingerprint: p.fingerprint.clone(),
    })
}

/// "Cancel".
pub fn declined_event() -> Ev {
    Ev::TrustCertificateDeclined
}

/// "Trust new certificate" on a Server whose certificate changed.
pub fn trust_new_event(url: &str) -> Ev {
    Ev::TrustNewCertificateRequested {
        url: url.to_owned(),
    }
}
