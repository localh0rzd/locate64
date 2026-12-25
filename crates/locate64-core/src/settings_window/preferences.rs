//! Appearance, language, History and native thumbnail settings.
//!
//! Config keys: `[appearance] theme = "system" | "light" | "dark"` and
//! `language = "en" | "de"` (no `language` key: the OS or browser language);
//! `[history] limit`; `[thumbnails] slow_link`, `network_limit_mb` and the
//! per-mount overrides `[thumbnails.mount_limit_mb] "<mount path>" = <MB>`
//! (content-access spec: default 16 MB).
//!
//! Like Remap rules these act at once and are written to the config file
//! directly (on the web, where there is none, the host stores theme,
//! language and History limit with `StorePreferences`): a
//! theme or language change must show at once, and the host learns of it
//! with `ThemeChanged` / `LanguageChanged`. A value that is not valid is not
//! written; the section keeps what was typed and says why. A hand-written
//! value that is not valid reads as the default.
//!
//! Which control sends what: the theme and language pickers send
//! `ThemeChosen` / `LanguageChosen`; the History field `HistoryLimitEdited`
//! while typing and `HistoryLimitCommitted` on Enter or blur, "Clear
//! History" `HistoryClearRequested`, then its confirmation
//! `HistoryClearConfirmed` / `HistoryClearCancelled`; the thumbnail controls
//! `ThumbnailSlowLinkToggled`, `ThumbnailNetworkLimitEdited` while typing and
//! `ThumbnailNetworkLimitCommitted` on Enter or blur; the "add a per-mount
//! limit" fields `ThumbnailMountLimitEdited` while typing and
//! `ThumbnailMountLimitSet` on Enter or when focus leaves both, and each row
//! `ThumbnailMountLimitRemoved`.
//!
//! [`opens_settings`] is the shortcut that opens the Settings window.

use super::config_patch::ConfigPatch;
use super::{StoredPreferences, set_value};
use crate::message::Message;
use crate::search_window::{HISTORY_LIMIT, Key, Language, Modifiers, command_modifier};
use toml_edit::{DocumentMut, Item, Table, TableLike, value};

/// The theme setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum Theme {
    /// Follow the OS.
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

/// What the OS or a fixed theme makes the window look like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ColorScheme {
    /// Light colours.
    #[default]
    Light,
    /// Dark colours.
    Dark,
}

impl Theme {
    /// The colour scheme this theme gives when the OS prefers `os`.
    pub fn resolve(self, os: ColorScheme) -> ColorScheme {
        match self {
            Theme::System => os,
            Theme::Light => ColorScheme::Light,
            Theme::Dark => ColorScheme::Dark,
        }
    }

    /// Every theme, in the picker's order.
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    /// The config value.
    pub fn code(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    fn from_code(code: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.code() == code)
    }
}

/// Most Queries the History limit can ask for.
pub const HISTORY_LIMIT_MAX: u32 = 1000;
/// The History limit when the config has none.
pub const HISTORY_LIMIT_DEFAULT: u32 = HISTORY_LIMIT as u32;
/// Largest thumbnail size limit, in MB.
pub const THUMBNAIL_LIMIT_MAX_MB: u32 = 10_000;
/// The network thumbnail size limit when the config has none, in MB.
pub const THUMBNAIL_LIMIT_DEFAULT_MB: u32 = 16;

/// The `[thumbnails]` config table as the GUI's thumbnail policy reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ThumbnailSettings {
    /// Local generation for network shares is off.
    pub slow_link: bool,
    /// Size limit for network mounts without their own, in MB.
    pub network_limit_mb: u32,
    /// Per-mount limits in MB, by mount path.
    pub mount_limit_mb: std::collections::BTreeMap<String, u32>,
}

impl Default for ThumbnailSettings {
    fn default() -> Self {
        ThumbnailSettings {
            slow_link: false,
            network_limit_mb: THUMBNAIL_LIMIT_DEFAULT_MB,
            mount_limit_mb: Default::default(),
        }
    }
}

impl ThumbnailSettings {
    /// The size limit of `mount` in bytes. A mount without an entry uses
    /// `network_limit_mb`. Entries are matched against the mount path as the
    /// probe reports it (for a bind mount, the target path).
    pub fn limit_bytes(&self, mount: &str) -> u64 {
        let mb = self
            .mount_limit_mb
            .get(mount)
            .copied()
            .unwrap_or(self.network_limit_mb);
        u64::from(mb) << 20
    }
}

/// Reads the `[thumbnails]` keys from the config document; a missing table or
/// a wrong or out-of-range value falls back to the default for that key.
pub fn thumbnail_settings(doc: &DocumentMut) -> ThumbnailSettings {
    ThumbnailSettings {
        slow_link: slow_link(doc),
        network_limit_mb: network_limit(doc),
        mount_limit_mb: mount_limits(doc)
            .into_iter()
            .map(|m| (m.mount, m.limit_mb))
            .collect(),
    }
}

/// [`thumbnail_settings`] of config text; unparsable text gives the defaults.
pub fn thumbnail_settings_from_text(text: &str) -> ThumbnailSettings {
    text.parse::<DocumentMut>()
        .map(|doc| thumbnail_settings(&doc))
        .unwrap_or_default()
}

/// The language in use: the `[appearance] language` of `doc`, else the one
/// of the OS locale (`de-DE`, `de_DE.UTF-8`), else English. The flag says
/// whether it came from the OS.
fn language_of(doc: &DocumentMut, os_language: Option<&str>) -> (Language, bool) {
    match raw_language(doc) {
        Some(l) => (l, false),
        None => {
            let os = os_language
                .and_then(|code| code.split(['-', '_', '.', '@']).next())
                .and_then(|code| Language::from_code(&code.to_ascii_lowercase()))
                .unwrap_or_default();
            (os, true)
        }
    }
}

/// The language in use for config text and the OS locale; unparsable text
/// counts as no override.
pub fn language_from_text(text: &str, os_language: Option<&str>) -> Language {
    let doc = text.parse::<DocumentMut>().unwrap_or_default();
    language_of(&doc, os_language).0
}

/// The `[history] limit` of config text; missing, invalid or unparsable gives
/// [`HISTORY_LIMIT_DEFAULT`].
pub fn history_limit_from_text(text: &str) -> u32 {
    let doc = text.parse::<DocumentMut>().unwrap_or_default();
    read_number(&doc, "history", "limit", 0, HISTORY_LIMIT_MAX).unwrap_or(HISTORY_LIMIT_DEFAULT)
}

/// The `[appearance] theme` of config text, or `None` when it does not parse.
pub fn try_theme_from_text(text: &str) -> Option<Theme> {
    text.parse::<DocumentMut>().ok().map(|doc| theme(&doc))
}

/// The `[appearance] theme` of config text; missing or unparsable gives `System`.
pub fn theme_from_text(text: &str) -> Theme {
    text.parse::<DocumentMut>()
        .map(|doc| theme(&doc))
        .unwrap_or_default()
}

fn mount_limits(doc: &DocumentMut) -> Vec<MountLimitView> {
    let mut mounts: Vec<MountLimitView> = doc
        .get("thumbnails")
        .and_then(|t| t.get("mount_limit_mb"))
        .and_then(Item::as_table_like)
        .map(|t| {
            t.iter()
                .filter_map(|(mount, item)| {
                    let n = item.as_integer()?;
                    let n = u32::try_from(n).ok()?;
                    (1..=THUMBNAIL_LIMIT_MAX_MB)
                        .contains(&n)
                        .then(|| MountLimitView {
                            mount: mount.to_string(),
                            limit_mb: n,
                        })
                })
                .collect()
        })
        .unwrap_or_default();
    mounts.sort_by(|a, b| a.mount.cmp(&b.mount));
    mounts
}

/// The Appearance and language part of the section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct AppearanceView {
    /// The theme chosen.
    pub theme: Theme,
    /// The language in use.
    pub language: Language,
    /// The language is the OS or browser one, not chosen.
    pub language_from_os: bool,
    /// The colours in use: the theme resolved against the OS preference.
    pub color_scheme: ColorScheme,
}

/// The History part of the section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct HistoryView {
    /// How many entries are kept.
    pub limit: u32,
    /// What the limit field shows (what was typed while it is refused).
    pub limit_text: String,
    /// Why the typed limit was refused (`settings-history-error-limit`).
    pub limit_error: Option<Message>,
    /// The file's value, while the limit is being typed in and the file
    /// changed it too: offer `FieldFileValueUsed` and `FieldMineKept`
    /// (`FieldId::HistoryLimit`).
    pub limit_conflict: Option<String>,
    /// "Clear History" awaits the user's confirmation.
    pub clear_pending: bool,
}

/// A per-mount thumbnail size limit.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct MountLimitView {
    /// The mount's path.
    pub mount: String,
    /// The limit in MB.
    pub limit_mb: u32,
}

/// The native thumbnail part of the section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ThumbnailsView {
    /// Local generation for network shares is off.
    pub slow_link: bool,
    /// The size limit for network mounts without their own, in MB.
    pub network_limit_mb: u32,
    /// What the limit field shows.
    pub network_limit_text: String,
    /// Why the typed limit was refused (`settings-thumbnails-error-limit`).
    pub network_limit_error: Option<Message>,
    /// As [`HistoryView::limit_conflict`] (`FieldId::NetworkLimit`).
    pub network_limit_conflict: Option<String>,
    /// The per-mount limits, in mount-path order.
    pub mounts: Vec<MountLimitView>,
    /// What the "add a per-mount limit" mount field shows.
    pub new_mount: String,
    /// What its limit field shows.
    pub new_limit: String,
    /// Why the last per-mount edit was refused
    /// (`settings-thumbnails-error-limit` or `settings-thumbnails-error-mount`).
    pub mount_error: Option<Message>,
}

#[derive(Default)]
pub(super) struct PreferencesSection {
    no_thumbnails: bool,
    os_language: Option<String>,
    os_scheme: ColorScheme,
    limit_text: Option<String>,
    limit_error: Option<Message>,
    clear_pending: bool,
    network_text: Option<String>,
    network_error: Option<Message>,
    mount_error: Option<Message>,
    /// The mount and limit typed in the "add a per-mount limit" fields.
    mount_typed: Option<(String, String)>,
}

/// The web preferences the user chose since startup.
#[derive(Clone, Copy, Default)]
pub(super) struct Chosen {
    pub theme: bool,
    pub language: bool,
    pub history_limit: bool,
}

impl Chosen {
    pub fn any(self) -> bool {
        self.theme || self.language || self.history_limit
    }
}

/// What the host must be told about, to see a change.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Effective {
    pub theme: Theme,
    pub language: Language,
    pub scheme: ColorScheme,
}

impl PreferencesSection {
    pub fn new(no_thumbnails: bool, os_language: Option<String>) -> PreferencesSection {
        PreferencesSection {
            no_thumbnails,
            os_language,
            ..PreferencesSection::default()
        }
    }

    pub fn effective(&self, doc: &DocumentMut) -> Effective {
        Effective {
            theme: theme(doc),
            language: self.language(doc).0,
            scheme: theme(doc).resolve(self.os_scheme),
        }
    }

    /// Records what the OS prefers; whether it shows is up to the theme.
    pub fn set_os_scheme(&mut self, scheme: ColorScheme) {
        self.os_scheme = scheme;
    }

    /// The language in use and whether it is the OS's.
    fn language(&self, doc: &DocumentMut) -> (Language, bool) {
        language_of(doc, self.os_language.as_deref())
    }

    pub fn has_thumbnails(&self) -> bool {
        !self.no_thumbnails
    }

    /// The theme, language and History limit as the web keeps them.
    pub fn stored(&self, doc: &DocumentMut) -> StoredPreferences {
        StoredPreferences {
            theme: theme(doc),
            language: raw_language(doc),
            history_limit: read_number(doc, "history", "limit", 0, HISTORY_LIMIT_MAX),
        }
    }

    /// Takes what the web had stored, as if the config said so, except the
    /// fields already `chosen` since startup.
    pub fn load(&mut self, doc: &mut DocumentMut, stored: &StoredPreferences, chosen: Chosen) {
        if !chosen.theme {
            self.choose_theme(doc, stored.theme);
        }
        if !chosen.language {
            self.choose_language(doc, stored.language);
        }
        if !chosen.history_limit {
            match stored.history_limit.filter(|n| *n <= HISTORY_LIMIT_MAX) {
                Some(n) => set_key(doc, "history", "limit", value(i64::from(n))),
                None => {
                    remove_key(doc.as_table_mut(), "history", "limit");
                }
            }
        }
    }

    pub fn choose_theme(&mut self, doc: &mut DocumentMut, theme_: Theme) -> bool {
        if raw_theme(doc) == Some(theme_) {
            return false;
        }
        set_key(doc, "appearance", "theme", value(theme_.code()));
        true
    }

    pub fn choose_language(&mut self, doc: &mut DocumentMut, language: Option<Language>) -> bool {
        match language {
            Some(l) => {
                if self.language(doc) == (l, false) {
                    return false;
                }
                set_key(doc, "appearance", "language", value(l.code()));
                true
            }
            None => remove_key(doc.as_table_mut(), "appearance", "language"),
        }
    }

    pub fn edit_history_limit(&mut self, text: String) {
        self.limit_error = parse_number(&text, 0, HISTORY_LIMIT_MAX)
            .is_none()
            .then(|| Message::plain("settings-history-error-limit"));
        self.limit_text = Some(text);
    }

    /// Writes the typed limit when it is valid and differs from the applied
    /// one. An invalid text stays with its error (the focus rule: a line that
    /// goes when the focus does moves the buttons below it); it goes when the
    /// window closes ([`Self::drop_limit_text`]).
    pub fn commit_history_limit(&mut self, doc: &mut DocumentMut) -> bool {
        let Some(n) = self
            .limit_text
            .as_deref()
            .and_then(|t| parse_number(t, 0, HISTORY_LIMIT_MAX))
        else {
            return false;
        };
        self.limit_text = None;
        self.limit_error = None;
        if read_number(doc, "history", "limit", 0, HISTORY_LIMIT_MAX) == Some(n) {
            return false;
        }
        set_key(doc, "history", "limit", value(i64::from(n)));
        true
    }

    /// The History limit and the network limit as the file has them (the
    /// defaults when it has none).
    pub fn limits(&self, doc: &DocumentMut) -> (u32, u32) {
        (
            read_number(doc, "history", "limit", 0, HISTORY_LIMIT_MAX)
                .unwrap_or(HISTORY_LIMIT_DEFAULT),
            network_limit(doc),
        )
    }

    /// What is typed in the limit field `field` (`HistoryLimit` or `NetworkLimit`).
    pub fn typed_limit(&self, field: &super::FieldId) -> Option<&str> {
        match field {
            super::FieldId::HistoryLimit => self.limit_text.as_deref(),
            super::FieldId::NetworkLimit => self.network_text.as_deref(),
            _ => None,
        }
    }

    /// Whether the text typed in a limit field is one the field accepts.
    pub fn typed_limit_valid(&self, field: &super::FieldId) -> bool {
        match field {
            super::FieldId::HistoryLimit => self
                .limit_text
                .as_deref()
                .is_some_and(|t| parse_number(t, 0, HISTORY_LIMIT_MAX).is_some()),
            super::FieldId::NetworkLimit => self
                .network_text
                .as_deref()
                .is_some_and(|t| parse_number(t, 1, THUMBNAIL_LIMIT_MAX_MB).is_some()),
            _ => false,
        }
    }

    /// `patch` without its change of the limit `field`.
    pub fn without_limit(&self, field: &super::FieldId, patch: &ConfigPatch) -> ConfigPatch {
        match field {
            super::FieldId::HistoryLimit => patch.without_key("history", "limit"),
            super::FieldId::NetworkLimit => patch.without_key("thumbnails", "network_limit_mb"),
            _ => patch.clone(),
        }
    }

    /// The text typed in a limit field is `text` (as typed, with its error).
    pub fn type_limit(&mut self, field: &super::FieldId, text: String) {
        match field {
            super::FieldId::HistoryLimit => self.edit_history_limit(text),
            super::FieldId::NetworkLimit => self.edit_network_limit(text),
            _ => {}
        }
    }

    pub fn drop_limit_text(&mut self, field: &super::FieldId) {
        match field {
            super::FieldId::HistoryLimit => {
                self.limit_text = None;
                self.limit_error = None;
            }
            super::FieldId::NetworkLimit => {
                self.network_text = None;
                self.network_error = None;
            }
            _ => {}
        }
    }

    pub fn clear_requested(&mut self) {
        self.clear_pending = true;
    }

    /// Whether the clear was pending (and is now taken).
    pub fn clear_answered(&mut self) -> bool {
        std::mem::take(&mut self.clear_pending)
    }

    pub fn toggle_slow_link(&mut self, doc: &mut DocumentMut, on: bool) -> bool {
        if self.no_thumbnails || raw_slow_link(doc) == Some(on) {
            return false;
        }
        set_key(doc, "thumbnails", "slow_link", value(on));
        true
    }

    pub fn edit_network_limit(&mut self, text: String) {
        if self.no_thumbnails {
            return;
        }
        self.network_error = parse_number(&text, 1, THUMBNAIL_LIMIT_MAX_MB)
            .is_none()
            .then(|| Message::plain("settings-thumbnails-error-limit"));
        self.network_text = Some(text);
    }

    /// As [`Self::commit_history_limit`], for the network size limit.
    pub fn commit_network_limit(&mut self, doc: &mut DocumentMut) -> bool {
        let Some(n) = self
            .network_text
            .as_deref()
            .and_then(|t| parse_number(t, 1, THUMBNAIL_LIMIT_MAX_MB))
        else {
            return false;
        };
        self.network_text = None;
        self.network_error = None;
        if raw_network_limit(doc) == Some(n) {
            return false;
        }
        set_key(doc, "thumbnails", "network_limit_mb", value(i64::from(n)));
        true
    }

    pub fn edit_mount_limit(&mut self, mount: String, limit: String) {
        if self.no_thumbnails {
            return;
        }
        if mount.trim().is_empty() && limit.trim().is_empty() {
            self.mount_typed = None;
            self.mount_error = None;
        } else {
            self.mount_typed = Some((mount, limit));
        }
    }

    /// Whether the "add a per-mount limit" fields hold text.
    pub fn mount_limit_pending(&self) -> bool {
        self.mount_typed.is_some()
    }

    pub fn drop_mount_limit(&mut self) {
        self.mount_typed = None;
        self.mount_error = None;
    }

    /// The fields were committed. While either is empty the entry is still
    /// being typed: nothing is said.
    pub fn set_mount_limit(&mut self, doc: &mut DocumentMut, mount: &str, text: &str) -> bool {
        if self.no_thumbnails || mount.trim().is_empty() || text.trim().is_empty() {
            return false;
        }
        self.write_mount_limit(doc, mount, text)
    }

    /// The footer's Save of the typed entry: says what is wrong with it.
    pub fn save_mount_limit(&mut self, doc: &mut DocumentMut) -> bool {
        match self.mount_typed.clone() {
            Some((mount, limit)) => self.write_mount_limit(doc, &mount, &limit),
            None => false,
        }
    }

    /// Whether the document changed.
    fn write_mount_limit(&mut self, doc: &mut DocumentMut, mount: &str, text: &str) -> bool {
        let typed = (mount.to_string(), text.to_string());
        let mount = mount.trim();
        if mount.is_empty() {
            self.mount_typed = Some(typed);
            self.mount_error = Some(Message::plain("settings-thumbnails-error-mount"));
            return false;
        }
        let Some(n) = parse_number(text, 1, THUMBNAIL_LIMIT_MAX_MB) else {
            self.mount_typed = Some(typed);
            self.mount_error = Some(Message::plain("settings-thumbnails-error-limit"));
            return false;
        };
        self.mount_typed = None;
        self.mount_error = None;
        let raw = doc
            .get("thumbnails")
            .and_then(|t| t.get("mount_limit_mb"))
            .and_then(Item::as_table_like)
            .and_then(|m| m.get(mount))
            .and_then(Item::as_integer);
        if raw == Some(i64::from(n)) {
            return false;
        }
        let table = ensure_table(doc, "thumbnails");
        if !table.get("mount_limit_mb").is_some_and(Item::is_table_like) {
            table.insert("mount_limit_mb", Item::Table(Table::new()));
        }
        if let Some(mounts) = table
            .get_mut("mount_limit_mb")
            .and_then(Item::as_table_like_mut)
        {
            set_value(mounts, mount, toml_edit::Value::from(i64::from(n)));
        }
        true
    }

    pub fn remove_mount_limit(&mut self, doc: &mut DocumentMut, mount: &str) -> bool {
        if self.no_thumbnails {
            return false;
        }
        self.mount_error = None;
        let Some(table) = doc.get_mut("thumbnails").and_then(Item::as_table_like_mut) else {
            return false;
        };
        remove_key(table, "mount_limit_mb", mount.trim())
    }

    pub fn appearance_view(&self, doc: &DocumentMut) -> AppearanceView {
        let (language, language_from_os) = self.language(doc);
        AppearanceView {
            theme: theme(doc),
            language,
            language_from_os,
            color_scheme: theme(doc).resolve(self.os_scheme),
        }
    }

    pub fn history_view(&self, doc: &DocumentMut) -> HistoryView {
        let limit = read_number(doc, "history", "limit", 0, HISTORY_LIMIT_MAX)
            .unwrap_or(HISTORY_LIMIT_DEFAULT);
        HistoryView {
            limit,
            limit_text: self.limit_text.clone().unwrap_or_else(|| limit.to_string()),
            limit_error: self.limit_error.clone(),
            limit_conflict: None,
            clear_pending: self.clear_pending,
        }
    }

    pub fn thumbnails_view(&self, doc: &DocumentMut) -> Option<ThumbnailsView> {
        if self.no_thumbnails {
            return None;
        }
        let limit = network_limit(doc);
        let mounts = mount_limits(doc);
        let (new_mount, new_limit) = self.mount_typed.clone().unwrap_or_default();
        Some(ThumbnailsView {
            slow_link: slow_link(doc),
            network_limit_mb: limit,
            network_limit_text: self
                .network_text
                .clone()
                .unwrap_or_else(|| limit.to_string()),
            network_limit_error: self.network_error.clone(),
            network_limit_conflict: None,
            mounts,
            new_mount,
            new_limit,
            mount_error: self.mount_error.clone(),
        })
    }
}

/// Whether a key press opens the Settings window: Ctrl+, (Cmd+, on macOS).
pub fn opens_settings(key: Key, modifiers: Modifiers, macos: bool) -> bool {
    key == Key::Char(',') && command_modifier(modifiers, macos) && !modifiers.shift
}

fn raw_theme(doc: &DocumentMut) -> Option<Theme> {
    doc.get("appearance")
        .and_then(|a| a.get("theme"))
        .and_then(Item::as_str)
        .and_then(Theme::from_code)
}

/// Removes `key` from the table `table` of `parent`, and the table too when
/// that leaves it empty; whether the key was there.
fn remove_key(parent: &mut dyn TableLike, table: &str, key: &str) -> bool {
    let Some(t) = parent.get_mut(table).and_then(Item::as_table_like_mut) else {
        return false;
    };
    let removed = t.remove(key).is_some();
    if removed && t.is_empty() {
        parent.remove(table);
    }
    removed
}

fn raw_language(doc: &DocumentMut) -> Option<Language> {
    doc.get("appearance")
        .and_then(|a| a.get("language"))
        .and_then(Item::as_str)
        .and_then(Language::from_code)
}

fn theme(doc: &DocumentMut) -> Theme {
    raw_theme(doc).unwrap_or_default()
}

fn parse_number(text: &str, min: u32, max: u32) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|n| (min..=max).contains(n))
}

fn read_number(doc: &DocumentMut, table: &str, key: &str, min: u32, max: u32) -> Option<u32> {
    let n = doc.get(table)?.get(key)?.as_integer()?;
    u32::try_from(n).ok().filter(|n| (min..=max).contains(n))
}

fn ensure_table<'a>(doc: &'a mut DocumentMut, name: &str) -> &'a mut dyn TableLike {
    if !doc.get(name).is_some_and(Item::is_table_like) {
        doc.as_table_mut().insert(name, Item::Table(Table::new()));
    }
    doc.get_mut(name)
        .and_then(Item::as_table_like_mut)
        .expect("just made a table")
}

fn set_key(doc: &mut DocumentMut, table: &str, key: &str, new: Item) {
    if let Ok(v) = new.into_value() {
        set_value(ensure_table(doc, table), key, v);
    }
}

fn raw_slow_link(doc: &DocumentMut) -> Option<bool> {
    doc.get("thumbnails")
        .and_then(|t| t.get("slow_link"))
        .and_then(Item::as_bool)
}

fn slow_link(doc: &DocumentMut) -> bool {
    raw_slow_link(doc).unwrap_or(false)
}

fn raw_network_limit(doc: &DocumentMut) -> Option<u32> {
    read_number(
        doc,
        "thumbnails",
        "network_limit_mb",
        1,
        THUMBNAIL_LIMIT_MAX_MB,
    )
}

fn network_limit(doc: &DocumentMut) -> u32 {
    raw_network_limit(doc).unwrap_or(THUMBNAIL_LIMIT_DEFAULT_MB)
}

#[cfg(test)]
mod thumbnail_settings_tests {
    use super::*;

    const MB: u64 = 1 << 20;

    #[test]
    fn reads_the_thumbnails_table() {
        let s = thumbnail_settings_from_text(
            "[thumbnails]\nslow_link = true\nnetwork_limit_mb = 32\n\n[thumbnails.mount_limit_mb]\n\"/mnt/nas\" = 128\n\"/bad\" = 0\n",
        );
        assert!(s.slow_link);
        assert_eq!(s.network_limit_mb, 32);
        assert_eq!(s.limit_bytes("/mnt/nas"), 128 * MB);
        assert_eq!(s.limit_bytes("/bad"), 32 * MB);
        assert_eq!(s.limit_bytes("/other"), 32 * MB);
    }

    #[test]
    fn defaults_without_the_table_or_with_bad_text() {
        for text in ["", "[history]\nlimit = 5\n", "not toml ["] {
            assert_eq!(
                thumbnail_settings_from_text(text),
                ThumbnailSettings::default()
            );
        }
        assert_eq!(ThumbnailSettings::default().limit_bytes("/x"), 16 * MB);
    }
}
