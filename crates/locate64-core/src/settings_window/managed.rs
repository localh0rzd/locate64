//! What keeps overwriting a Server setting on every start: the seed file or
//! an environment variable. Shared by the Databases, Users and Access rules
//! parts of the Admin section.

use crate::message::Message;

/// What keeps overwriting a Database's or User's settings on restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ManagedBy {
    /// The seed file.
    Seed,
    /// An environment variable.
    Env,
}

impl ManagedBy {
    /// The `managed_by` of the Server's responses.
    pub fn from_wire(text: &str) -> Option<ManagedBy> {
        match text {
            "seed" => Some(ManagedBy::Seed),
            "env" => Some(ManagedBy::Env),
            _ => None,
        }
    }

    /// The message with the id for this source.
    pub(super) fn reason(self, seed: &'static str, env: &'static str) -> Message {
        Message::plain(match self {
            ManagedBy::Seed => seed,
            ManagedBy::Env => env,
        })
    }

    pub(super) fn user_reason(self) -> Message {
        self.reason("settings-users-managed-seed", "settings-users-managed-env")
    }

    pub(super) fn user_exists_reason(self) -> Message {
        self.reason(
            "settings-users-exists-managed-seed",
            "settings-users-exists-managed-env",
        )
    }

    pub(super) fn exclude_reason(self) -> Message {
        self.reason(
            "settings-global-exclusions-managed-seed",
            "settings-global-exclusions-managed-env",
        )
    }

    pub(super) fn rules_reason(self) -> Message {
        self.reason(
            "settings-access-managed-seed",
            "settings-access-managed-env",
        )
    }
}

/// What manages each of a User's settings (the seed overwrites only what it
/// states).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ManagedUser {
    /// The User's password.
    pub password: Option<ManagedBy>,
    /// Whether the User is disabled.
    pub disabled: Option<ManagedBy>,
    /// The User's Access rules.
    pub rules: Option<ManagedBy>,
    /// The User itself: the seed creates a seeded User again on restart, so
    /// deleting one is undone.
    pub exists: Option<ManagedBy>,
}
