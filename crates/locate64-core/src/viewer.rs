//! Who a window is shown to: a signed-in User, or the Guest.

/// The principal a window's host acts as on its Server.
///
/// The Guest is its own kind, never a User named `guest`: a Server may have a
/// User with that name, and that User is a [`Viewer::User`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Viewer {
    /// A signed-in User.
    #[default]
    User,
    /// The Guest: no credentials, only what the Guest's Access rules grant.
    Guest,
}

impl Viewer {
    /// Whether this is the Guest.
    pub fn is_guest(self) -> bool {
        self == Viewer::Guest
    }
}
