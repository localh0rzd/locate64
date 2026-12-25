//! What the results table and empty state show, as plain text.

use chrono::{FixedOffset, Local, Locale, TimeZone};
use locate64_core::search_window::{
    Message, MessageArg, Row, Sidebar, SourceHealth, SourceId, SourceRow, UserMenuItem, ViewState,
};
use locate64_core::settings_window::{
    AccessEffect, AccessPermission, ConnectionFailure, ConnectionStatus, PreviewAccess,
    PreviewNodeKind, ServerUpdateState, ServerUpdateTrigger,
};
use locate64_core::{TransformPreset, duration_ms_text, duration_text, size_text};

/// The text cells of one result row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowCells {
    pub size: String,
    pub modified: String,
    /// The Source column's text.
    pub source: String,
}

/// The cells the table shows for a row.
pub fn row_cells(row: &Row) -> RowCells {
    RowCells {
        size: size_text(row.hit.display_size()),
        modified: modified_text(row.hit.mtime()),
        source: row.source_name.to_string(),
    }
}

/// The message shown in place of the table, if any. "No Hits" only appears
/// once the current search has returned.
/// The Start panel has its own content (`views::start_cells`).
pub fn empty_state_text(view: &ViewState) -> Option<String> {
    view.notice.as_ref().map(message_text)
}

/// The `chrono` locale for an OS locale string such as `de_DE.UTF-8`,
/// `de-DE`, `zh-Hans-CN` or `ja_JP@x`; en_US for anything chrono has no
/// patterns for.
pub fn chrono_locale(os_locale: Option<&str>) -> Locale {
    let Some(text) = os_locale else {
        return Locale::en_US;
    };
    let tag = text
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .replace('-', "_");
    let mut parts = tag.split('_');
    let language = parts.next().unwrap_or("");
    // drop a BCP 47 script subtag ("Latn", "Hans")
    let rest: Vec<&str> = parts
        .filter(|p| !(p.len() == 4 && p.chars().all(|c| c.is_ascii_alphabetic())))
        .collect();
    if let Some(region) = rest.first()
        && let Ok(locale) = Locale::try_from(format!("{language}_{region}").as_str())
    {
        return locale;
    }
    // a bare language, or a region chrono lacks: the language's home region
    let home = match language {
        "en" => "US",
        "de" => "DE",
        "fr" => "FR",
        "es" => "ES",
        "it" => "IT",
        "nl" => "NL",
        "pl" => "PL",
        "pt" => "BR",
        "ru" => "RU",
        "tr" => "TR",
        "fi" => "FI",
        "hu" => "HU",
        "ja" => "JP",
        "ko" => "KR",
        "zh" => "CN",
        "cs" => "CZ",
        "da" => "DK",
        "el" => "GR",
        "sv" => "SE",
        "uk" => "UA",
        _ => return Locale::en_US,
    };
    Locale::try_from(format!("{language}_{home}").as_str()).unwrap_or(Locale::en_US)
}

/// The locale string dates use on Linux: `LC_ALL`, then `LC_TIME`, then
/// `LANG`; the first that is set and non-empty.
pub fn time_locale_from_env(
    lc_all: Option<&str>,
    lc_time: Option<&str>,
    lang: Option<&str>,
) -> Option<String> {
    [lc_all, lc_time, lang]
        .into_iter()
        .flatten()
        .find(|v| !v.is_empty())
        .map(str::to_owned)
}

/// A Unix timestamp as the locale's short date and time (12 or 24 hours as
/// the locale does it), in `tz`. Out of chrono's range: the plain number.
pub fn date_time_text<Tz: TimeZone>(unix_seconds: i64, locale: Locale, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    match tz.timestamp_opt(unix_seconds, 0).single() {
        Some(t) => {
            // a locale with no AM/PM marker (de_DE) has no 12-hour form
            let twelve_hour = !t.format_localized("%p", locale).to_string().is_empty()
                && t.format_localized("%X", locale).to_string()
                    == t.format_localized("%r", locale).to_string();
            let pattern = if twelve_hour { "%x %I:%M %p" } else { "%x %R" };
            t.format_localized(pattern, locale).to_string()
        }
        // out of chrono's range, which is wider than any four-digit year
        None => unix_seconds.to_string(),
    }
}

thread_local! {
    static PINNED: std::cell::RefCell<Option<(Locale, FixedOffset)>> =
        const { std::cell::RefCell::new(None) };
}

/// Makes `modified_text` on this thread use `os_locale` and a fixed zone of
/// `utc_offset_secs` east of UTC until the guard drops. Exists only for tests.
#[doc(hidden)]
pub fn pin_date_format(os_locale: &str, utc_offset_secs: i32) -> PinnedDateFormat {
    let zone = FixedOffset::east_opt(utc_offset_secs).expect("offset within a day");
    PINNED.with(|p| *p.borrow_mut() = Some((chrono_locale(Some(os_locale)), zone)));
    PinnedDateFormat
}

/// Undoes `pin_date_format` when dropped. Exists only for tests.
#[doc(hidden)]
pub struct PinnedDateFormat;

impl Drop for PinnedDateFormat {
    fn drop(&mut self) {
        PINNED.with(|p| *p.borrow_mut() = None);
    }
}

/// The OS locale string dates use: on Linux the `LC_TIME` chain, elsewhere
/// the UI language.
fn os_time_locale() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        static ENV: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        ENV.get_or_init(|| {
            let var = |k| std::env::var(k).ok();
            time_locale_from_env(
                var("LC_ALL").as_deref(),
                var("LC_TIME").as_deref(),
                var("LANG").as_deref(),
            )
        })
        .clone()
    }
    #[cfg(not(target_os = "linux"))]
    {
        crate::desktop::native_locale()
    }
}

/// A Unix timestamp in the OS locale's short date + time and the local zone.
pub fn modified_text(unix_seconds: i64) -> String {
    if let Some((locale, zone)) = PINNED.with(|p| *p.borrow()) {
        return date_time_text(unix_seconds, locale, &zone);
    }
    date_time_text(
        unix_seconds,
        chrono_locale(os_time_locale().as_deref()),
        &Local,
    )
}

/// One line of the Sources sidebar: a group header or a Source row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarLine {
    /// A header names a group (local Databases or one Server); it has no checkbox.
    pub is_header: bool,
    /// The group name or the Source's Database name.
    pub text: String,
    /// The Source a row's checkbox toggles; `None` for headers.
    pub source: Option<SourceId>,
    pub checked: bool,
    /// Shows the unreachable icon; on a Server's header, all its Sources are.
    pub unreachable: bool,
    /// "synced 2 hours ago, updating 40%"; empty when neither applies. On a
    /// Server's header, "unreachable" when no Databases of it are known.
    pub detail: String,
    /// On a Server's header, the Server's name (as in `Source::server`).
    pub server: Option<String>,
    /// On a Server's header, its ⋯ User menu items; empty elsewhere.
    pub user_menu: Vec<UserMenuEntry>,
    /// A Database row has a ⋯ menu: Update now / Stop (not for a Server's
    /// Database seen by a User who is not its Admin) and Sync now (for a
    /// Database marked for syncing).
    pub has_row_menu: bool,
    /// The menu has the Update items (Update now, Stop).
    pub has_update_items: bool,
    /// "Sync now" is offered.
    pub can_sync_now: bool,
    /// "Update now" is offered.
    pub can_start: bool,
    /// "Stop" is offered.
    pub can_stop: bool,
    /// Stop must be confirmed first (the Update ran for over a minute).
    pub stop_needs_confirmation: bool,
    /// The local header has a ⋯ menu with "Update all".
    pub has_update_all: bool,
    /// "Update all" is offered.
    pub can_update_all: bool,
}

/// An item of a Server's ⋯ menu with its name: the label and the item the
/// window sends back come from this one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserMenuEntry {
    pub item: UserMenuItem,
    pub label: &'static str,
}

/// The entry of `item`.
// TODO(fluent)
pub fn user_menu_entry(item: UserMenuItem) -> UserMenuEntry {
    let label = match item {
        UserMenuItem::Account => "Account\u{2026}",
        UserMenuItem::AccountSavedSearches => "Account Saved searches",
        UserMenuItem::SignOut => "Sign out",
        UserMenuItem::SignIn => "Sign in",
    };
    UserMenuEntry { item, label }
}

/// The line of one Source row.
pub fn source_line(row: &SourceRow) -> SidebarLine {
    let mut detail = Vec::new();
    if let Some(m) = &row.last_synced {
        detail.push(message_text(m));
    }
    if let Some(m) = &row.sync_line {
        detail.push(message_text(m));
    }
    if let Some(m) = &row.update.line {
        detail.push(message_text(m));
    }
    let has_update_items = row.update.can_start || row.update.can_stop;
    SidebarLine {
        is_header: false,
        text: row.display_name.clone(),
        source: Some(row.source.clone()),
        checked: row.checked,
        unreachable: row.health == SourceHealth::Unreachable,
        detail: detail.join(", "),
        server: None,
        user_menu: Vec::new(),
        has_row_menu: has_update_items || row.can_sync_now,
        has_update_items,
        can_sync_now: row.can_sync_now,
        can_start: row.update.can_start,
        can_stop: row.update.can_stop,
        stop_needs_confirmation: row.update.stop_needs_confirmation,
        has_update_all: false,
        can_update_all: false,
    }
}

/// The sidebar's groups flattened into lines: a header per group, then its rows.
pub fn sidebar_lines(sidebar: &Sidebar) -> Vec<SidebarLine> {
    let mut lines = Vec::new();
    for group in &sidebar.groups {
        lines.push(SidebarLine {
            is_header: true,
            text: group.server.clone().unwrap_or_else(|| "Local".to_string()),
            source: None,
            checked: false,
            unreachable: group.unreachable,
            // no rows below it to say so
            // TODO(fluent)
            detail: if group.unreachable && group.rows.is_empty() {
                "unreachable".to_string()
            } else {
                String::new()
            },
            server: group.server.clone(),
            user_menu: group
                .user_menu
                .iter()
                .copied()
                .map(user_menu_entry)
                .collect(),
            has_row_menu: false,
            has_update_items: false,
            can_sync_now: false,
            can_start: false,
            can_stop: false,
            stop_needs_confirmation: false,
            has_update_all: group.server.is_none(),
            can_update_all: group.server.is_none() && sidebar.can_update_all,
        });
        lines.extend(group.rows.iter().map(source_line));
    }
    lines
}

fn arg_text(args: &[(&'static str, MessageArg)], name: &str) -> String {
    match args.iter().find(|(n, _)| *n == name) {
        Some((_, MessageArg::Number(n))) => n.to_string(),
        Some((_, MessageArg::Text(t))) => t.clone(),
        Some((_, MessageArg::List(items))) => items.join(", "),
        None => String::new(),
    }
}

fn arg_number(args: &[(&'static str, MessageArg)], name: &str) -> u64 {
    match args.iter().find(|(n, _)| *n == name) {
        Some((_, MessageArg::Number(n))) => *n,
        _ => 0,
    }
}

/// A count such as `1M` or `10k`; exact below 1000 or when not round.
fn compact_count(n: u64) -> String {
    if n >= 1_000_000 && n.is_multiple_of(1_000_000) {
        format!("{}M", n / 1_000_000)
    } else if n >= 1000 && n.is_multiple_of(1000) {
        format!("{}k", n / 1000)
    } else {
        n.to_string()
    }
}

/// `1234` as `1.2 k`, `1_200_000` as `1.2 M`; small counts as they are.
fn entries_text(n: u64) -> String {
    for (size, unit) in [(1_000_000_000, "G"), (1_000_000, "M"), (1_000, "k")] {
        if n >= size {
            let tenths = n * 10 / size;
            return format!("{}.{} {unit}", tenths / 10, tenths % 10);
        }
    }
    n.to_string()
}

/// "Update of <database>[ on <server>] <what>".
fn update_notice(message: &Message, what: &str) -> String {
    let server = match arg_text(&message.args, "server") {
        s if s.is_empty() => s,
        s => format!(" on {s}"),
    };
    format!(
        "Update of {}{server} {what}",
        arg_text(&message.args, "database")
    )
}

/// `1234567` as `1,234,567`.
// TODO(fluent)
pub fn count_text(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The "last Update" line of Settings.
// TODO(fluent)
pub fn last_update_text(
    finished_at: u64,
    entries: Option<u64>,
    duration_ms: u64,
    errors: usize,
    excluded_dirs: usize,
) -> String {
    let errors = match errors {
        0 => String::new(),
        n => format!(", {}", update_record_errors_text(n as u64)),
    };
    let excluded = match excluded_dirs {
        0 => String::new(),
        n => format!(", {}", update_record_excluded_text(n as u64)),
    };
    let entries = entries
        .map(|n| format!(", {} entries", count_text(n)))
        .unwrap_or_default();
    format!(
        "Last Update: {}{entries} in {}{errors}{excluded}",
        modified_text(finished_at as i64),
        duration_ms_text(duration_ms)
    )
}

/// The summary of the Update history panel of Database `name` (named: a Server
/// with two Databases has two panels).
// TODO(fluent)
pub fn update_history_title(name: &str, count: Option<usize>) -> String {
    match count {
        None => format!("Update history of {name}"),
        Some(1) => format!("Update history of {name} (1 Update)"),
        Some(n) => format!("Update history of {name} ({n} Updates)"),
    }
}

/// The empty-state line of the Update history panel.
// TODO(fluent)
pub const UPDATE_HISTORY_NONE: &str = "No Updates recorded";

/// The line of an Update history panel whose first answer has not arrived.
// TODO(fluent)
pub const UPDATE_HISTORY_LOADING: &str = "Loading\u{2026}";

/// What started a recorded Update.
// TODO(fluent)
pub fn update_trigger_text(trigger: ServerUpdateTrigger) -> &'static str {
    match trigger {
        ServerUpdateTrigger::Manual => "started by hand",
        ServerUpdateTrigger::Schedule => "scheduled",
    }
}

/// "1,234 entries in 5.0 s": what a recorded Update made.
// TODO(fluent)
pub fn update_record_result_text(entries: u64, duration_ms: u64) -> String {
    let unit = if entries == 1 { "entry" } else { "entries" };
    format!(
        "{} {unit} in {}",
        count_text(entries),
        duration_ms_text(duration_ms)
    )
}

/// "skipped 2 excluded directories".
// TODO(fluent)
pub fn update_record_excluded_text(dirs: u64) -> String {
    match dirs {
        1 => "skipped 1 excluded directory".to_string(),
        n => format!("skipped {n} excluded directories"),
    }
}

/// "3 errors".
// TODO(fluent)
pub fn update_record_errors_text(errors: u64) -> String {
    match errors {
        1 => "1 error".to_string(),
        n => format!("{n} errors"),
    }
}

/// Where a Server's Database stands, as a few words; empty before the status is known.
// TODO(fluent)
pub fn server_state_text(state: Option<ServerUpdateState>) -> &'static str {
    match state {
        Some(ServerUpdateState::Idle) => "Idle",
        Some(ServerUpdateState::Queued) => "Update queued",
        Some(ServerUpdateState::Running) => "Updating",
        Some(ServerUpdateState::Failed) => "Last Update failed",
        Some(ServerUpdateState::NeverUpdated) => "Never updated",
        Some(ServerUpdateState::Unreadable) => "Index unreadable",
        None => "",
    }
}

/// "Idle, last updated 2023-11-14 22:13, 1,234 entries".
// TODO(fluent)
pub fn server_database_detail(
    state: Option<ServerUpdateState>,
    last_updated: Option<u64>,
    entries: Option<u64>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let state = server_state_text(state);
    if !state.is_empty() {
        parts.push(state.to_string());
    }
    if let Some(at) = last_updated {
        parts.push(format!("last updated {}", modified_text(at as i64)));
    }
    if let Some(entries) = entries {
        parts.push(format!("{} entries", count_text(entries)));
    }
    parts.join(", ")
}

/// The labels of the Transform `choices`, in their order.
// TODO(fluent)
pub fn transform_choice_labels(choices: &[TransformPreset]) -> Vec<String> {
    choices
        .iter()
        .map(|c| {
            match c {
                TransformPreset::None => "None",
                TransformPreset::AccentFolding => "Accent folding",
                TransformPreset::Custom => "Custom ID",
            }
            .to_string()
        })
        .collect()
}

/// The index of `preset` among the Transform `choices` (0, "None", when it is not offered).
pub fn transform_index(choices: &[TransformPreset], preset: TransformPreset) -> usize {
    choices.iter().position(|c| *c == preset).unwrap_or(0)
}

/// The question of deleting a Database from a Server.
// TODO(fluent)
pub fn server_database_delete_prompt(name: &str) -> String {
    format!("Delete the Database {name} and its Index from the Server?")
}

/// The explanation above the fingerprint a Server with an untrusted certificate presented.
// TODO(fluent)
pub fn certificate_prompt_text(url: &str) -> String {
    format!(
        "{url} presented a certificate that is not publicly trusted. Compare this SHA-256 \
         fingerprint with the one the Server printed, and trust it only if they match."
    )
}

/// What is wrong when a pinned Server presents another certificate; the error
/// text and the per-Server warning both start with it.
// TODO(fluent)
const CERTIFICATE_CHANGED: &str = "The Server's certificate is not the pinned one. \
     Nothing is sent to it until you trust the new certificate.";

/// The warning on a pinned Server that presents another certificate.
// TODO(fluent)
pub fn certificate_changed_text(pinned: &str, presented: &str) -> String {
    format!(
        "{CERTIFICATE_CHANGED} \
         Check the new fingerprint against the one the Server printed first.\n\
         Pinned: {pinned}\nPresented now: {presented}"
    )
}

/// The first entry of the Access rules User chooser.
// TODO(fluent)
pub const ACCESS_CHOOSE_USER: &str = "Choose a User\u{2026}";
/// The first entry of the Access rules Database filter.
// TODO(fluent)
pub const ACCESS_ALL_DATABASES: &str = "All Databases";
/// Shown once above rules that overlap.
// TODO(fluent)
pub const ACCESS_DENY_WINS: &str =
    "Where rules overlap, a deny wins over any allow, whatever the order.";
/// Shown when the subtree picker's search was cut off.
// TODO(fluent)
pub const ACCESS_PICKER_TRUNCATED: &str =
    "The Database is large: some folders may be missing from this list.";

/// The effect choices of the Access rule form, with their labels.
// TODO(fluent)
pub const ACCESS_EFFECT_CHOICES: [(AccessEffect, &str); 2] =
    [(AccessEffect::Allow, "Allow"), (AccessEffect::Deny, "Deny")];

/// The permission choices of the Access rule form, with their labels.
// TODO(fluent)
pub const ACCESS_PERMISSION_CHOICES: [(AccessPermission, &str); 2] = [
    (AccessPermission::Metadata, "Metadata only"),
    (AccessPermission::Content, "Metadata and content"),
];

pub fn access_effect_labels() -> Vec<String> {
    ACCESS_EFFECT_CHOICES
        .iter()
        .map(|(_, l)| (*l).into())
        .collect()
}

pub fn access_permission_labels() -> Vec<String> {
    ACCESS_PERMISSION_CHOICES
        .iter()
        .map(|(_, l)| (*l).into())
        .collect()
}

/// The effect of the chooser's entry `i`.
pub fn access_effect_at(i: usize) -> Option<AccessEffect> {
    ACCESS_EFFECT_CHOICES.get(i).map(|(e, _)| *e)
}

/// The chooser's entry for `effect`.
pub fn access_effect_index(effect: AccessEffect) -> usize {
    ACCESS_EFFECT_CHOICES
        .iter()
        .position(|(e, _)| *e == effect)
        .unwrap_or(0)
}

/// The permission of the chooser's entry `i`.
pub fn access_permission_at(i: usize) -> Option<AccessPermission> {
    ACCESS_PERMISSION_CHOICES.get(i).map(|(p, _)| *p)
}

/// The chooser's entry for `permission`.
pub fn access_permission_index(permission: AccessPermission) -> usize {
    ACCESS_PERMISSION_CHOICES
        .iter()
        .position(|(p, _)| *p == permission)
        .unwrap_or(0)
}

/// A rule of the list: "Allow main: /srv/pub (metadata only)", "Deny main:
/// /srv/pub", "Allow main: whole Database (metadata only)".
// TODO(fluent)
pub fn access_rule_text(
    database: &str,
    path: Option<&str>,
    effect: AccessEffect,
    permission: AccessPermission,
) -> String {
    let place = match path {
        Some(p) => format!("{database}: {p}"),
        None => format!("{database}: whole Database"),
    };
    match (effect, permission) {
        (AccessEffect::Allow, AccessPermission::Metadata) => {
            format!("Allow {place} (metadata only)")
        }
        (AccessEffect::Allow, AccessPermission::Content) => {
            format!("Allow {place} (metadata and content)")
        }
        (AccessEffect::Deny, _) => format!("Deny {place}"),
    }
}

/// A previewed Database: what the User sees of it.
// TODO(fluent)
pub fn access_preview_text(database: &str, access: PreviewAccess, entries: Option<u64>) -> String {
    let what = match access {
        PreviewAccess::None => "nothing",
        PreviewAccess::Full => "everything",
        PreviewAccess::Restricted => "only these folders",
    };
    match entries {
        Some(n) => format!("{database}: {what} ({} Entries)", count_text(n)),
        None => format!("{database}: {what}"),
    }
}

/// What a preview node is.
// TODO(fluent)
pub fn access_preview_node(kind: PreviewNodeKind) -> String {
    match kind {
        PreviewNodeKind::Allowed(AccessPermission::Metadata) => "allowed, metadata only",
        PreviewNodeKind::Allowed(AccessPermission::Content) => "allowed, metadata and content",
        PreviewNodeKind::Denied => "denied",
    }
    .into()
}

/// The question of deleting a User from a Server.
// TODO(fluent)
pub fn user_delete_prompt(name: &str) -> String {
    format!("Delete the User {name}? Their sessions and API tokens end too.")
}

/// The title of the dialog that lists one User's tokens and sessions.
// TODO(fluent)
pub fn credentials_dialog_title(user: &str) -> String {
    format!("Sessions and tokens: {user}")
}

/// The heading of a User's API token list.
// TODO(fluent)
pub const CREDENTIALS_TOKENS_HEADING: &str = "API tokens";
/// The heading of a User's session list.
// TODO(fluent)
pub const CREDENTIALS_SESSIONS_HEADING: &str = "Sessions";
/// An empty token list.
// TODO(fluent)
pub const CREDENTIALS_NO_TOKENS: &str = "No API tokens.";
/// An empty session list.
// TODO(fluent)
pub const CREDENTIALS_NO_SESSIONS: &str = "No sessions.";
/// The note of a clipboard copy that worked.
// TODO(fluent)
pub const CREDENTIALS_COPIED: &str = "Copied.";

/// A Unix timestamp in seconds, as `modified_text` shows it.
fn unix_text(seconds: u64) -> String {
    modified_text(i64::try_from(seconds).unwrap_or(i64::MAX))
}

/// When an API token was made.
// TODO(fluent)
pub fn token_created_text(created: u64) -> String {
    format!("created {}", unix_text(created))
}

/// When a session expires.
// TODO(fluent)
pub fn session_expires_text(expires: u64) -> String {
    format!("expires {}", unix_text(expires))
}

/// A session's name: the Server lists only its id.
// TODO(fluent)
pub fn session_title(id: i64) -> String {
    format!("Session {id}")
}

/// The title of the one-time sign-in link's dialog.
// TODO(fluent)
pub fn sign_in_link_title(user: &str) -> String {
    format!("Sign-in link for {user}")
}

/// Until when a sign-in link works.
// TODO(fluent)
pub fn sign_in_link_expiry_text(expires: u64) -> String {
    format!(
        "Works once, until {}. It is not shown again.",
        unix_text(expires)
    )
}

/// The title of the Server Database form.
// TODO(fluent)
pub fn database_form_title(editing: Option<&str>) -> String {
    match editing {
        Some(name) => format!("Edit {name}"),
        None => "New Database".to_string(),
    }
}

/// The line that says how many per-path errors are not listed.
// TODO(fluent)
pub fn more_errors_text(more: usize) -> String {
    format!("\u{2026} and {more} more")
}

/// English text of a Query error message.
fn query_error_text(message: &Message) -> String {
    let at = arg_number(&message.args, "position") + 1;
    let what = match message.id {
        "query-error-unclosed-paren" => "Unclosed parenthesis".to_string(),
        "query-error-empty-parens" => "Empty parentheses".to_string(),
        "query-error-unterminated-quote" => "Unterminated quote".to_string(),
        _ => arg_text(&message.args, "detail"),
    };
    format!("{what} at character {at}")
}

/// English text of a model message.
// TODO(search-window/16 later pass): replace with the shared Fluent catalogs.
pub fn message_text(message: &Message) -> String {
    let count = arg_text(&message.args, "count");
    let sources = if count == "1" { "Source" } else { "Sources" };
    let age = arg_text(&message.args, "age");
    let unit = arg_text(&message.args, "age_unit");
    let unit = if age == "1" {
        unit.trim_end_matches('s')
    } else {
        &unit
    };
    match message.id {
        "warning-sources-unreachable" => format!("{count} {sources} unreachable"),
        "warning-servers-unreachable" => format!(
            "{} unreachable: {}",
            if count == "1" { "Server" } else { "Servers" },
            arg_text(&message.args, "servers")
        ),
        "warning-sources-unreachable-synced" => {
            format!(
                "{count} {sources} unreachable \u{2014} showing Synced index from {age} {unit} ago"
            )
        }
        "warning-storage-refused" => format!(
            "{count} {} the browser may delete the stored index",
            if count == "1" { "Database:" } else { "Databases:" }
        ),
        "warning-storage-evicted" => format!(
            "{count} {} the browser deleted the stored index",
            if count == "1" { "Database:" } else { "Databases:" }
        ),
        "warning-storage-damaged" => format!(
            "{count} {} the stored index was damaged and locate64 deleted it",
            if count == "1" { "Database:" } else { "Databases:" }
        ),
        "warning-storage-unavailable" => format!(
            "{count} {} this browser cannot store an index",
            if count == "1" { "Database:" } else { "Databases:" }
        ),
        // TODO(fluent)
        "status-source-gone" => format!(
            "{} '{}' {} no longer available",
            if count == "1" { "Database" } else { "Databases" },
            arg_text(&message.args, "name"),
            if count == "1" { "is" } else { "are" },
        ),
        "notice-no-databases" => "No Databases configured".into(),
        "notice-no-source-selected" => "No Source selected".into(),
        "notice-no-hits" => format!("No Hits in {}", arg_text(&message.args, "sources")),
        id if id.starts_with("query-error") => query_error_text(message),
        "status-hit-count" => format!("{count} Hits"),
        "status-hit-count-capped" => format!(
            "{}+ Hits \u{2014} refine your Query",
            compact_count(arg_number(&message.args, "cap"))
        ),
        // TODO(fluent)
        "status-streaming" => format!("Searching\u{2026} {count} Hits so far"),
        "status-hit-count-incomplete" => format!("{count} Hits (incomplete)"),
        "status-rate-limited" => format!(
            "Too many searches, try again in {} s",
            arg_number(&message.args, "seconds")
        ),
        // TODO(fluent)
        "saved-search-unavailable" => "That Saved search no longer exists.".into(),
        "saved-search-save-failed" => "The Saved search could not be saved.".into(),
        "saved-search-skipped" => "Some Saved searches could not be used.".into(),
        "sync-error-source" => "The Server's Chunk list could not be fetched.".into(),
        "sync-error-unsupported-format" => format!(
            "This Server's Export format (version {}) needs a newer locate64.",
            arg_text(&message.args, "version")
        ),
        "sync-error-fetch" => "Fetching from the Server failed. Chunks already fetched are kept.".into(),
        "sync-error-corrupt-chunk" => {
            "A Chunk fetched from the Server was damaged and stayed damaged after retries.".into()
        }
        "sync-error-store" => "The local Chunk store could not be read or written.".into(),
        "sync-error-export" => "The Synced index could not be assembled from its Chunks.".into(),
        "sync-error-access-withdrawn" => "The Server no longer lets you sync this Database.".into(),
        "sync-error-version-gone" => "The Index version is no longer on the Server. Sync again.".into(),
        "cheat-path" => "Path contains the text".into(),
        "cheat-ext" => "File extension".into(),
        "cheat-type" => "Entry type: file, dir or link".into(),
        "cheat-size" => "Size comparison: >, <, or a range".into(),
        "cheat-modified" => "Modified in a year, month, day or range".into(),
        "cheat-created" => "Created in a year, month, day or range".into(),
        "cheat-regex" => "Regular expression on the name".into(),
        "cheat-case" => "Match case".into(),
        "cheat-fold" => "Turn off folding of accents and case".into(),
        "cheat-db" => "Only this Database".into(),
        "cheat-source" => "Only local or Server Sources".into(),
        // TODO(fluent)
        "update-queued" => "Queued".into(),
        "update-stopping" => "Stopping\u{2026}".into(),
        "update-phase-scanning" => "Scanning".into(),
        "update-phase-building" => "Building index".into(),
        "update-phase-writing" => "Writing index".into(),
        "update-compact-estimate" => format!(
            "\u{2248}{} % \u{b7} {} entries",
            arg_text(&message.args, "percent"),
            entries_text(arg_number(&message.args, "entries"))
        ),
        "update-running" => "Updating".into(),
        "update-field-phase" => "Phase".into(),
        "update-field-files" => "Files".into(),
        "update-field-folders" => "Folders".into(),
        "update-field-size" => "Total size".into(),
        "update-field-recent" => "Recently scanned".into(),
        "update-field-errors" => "Errors so far".into(),
        "update-field-elapsed" => "Time elapsed".into(),
        "update-field-percent" => "Progress".into(),
        "update-field-time-left" => "Time left".into(),
        "update-value-count" => count_text(arg_number(&message.args, "value")),
        "update-value-size" => size_text(Some(arg_number(&message.args, "bytes"))),
        "update-value-text" => arg_text(&message.args, "value"),
        "update-value-duration" => duration_text(arg_number(&message.args, "seconds")),
        "update-value-approx-percent" => {
            format!("\u{2248}{} %", arg_text(&message.args, "value"))
        }
        "update-value-approx-duration" => {
            format!("\u{2248}{}", duration_text(arg_number(&message.args, "seconds")))
        }
        "settings-databases-update-locked" => {
            "Another Update of this Database is running.".into()
        }
        "settings-databases-update-cancelled" => {
            "The Update was cancelled; the previous Index is kept.".into()
        }
        "settings-databases-update-failed-unknown" => {
            "The Update failed. The previous Index is kept.".into()
        }
        "settings-databases-update-failed" => format!(
            "The Update failed: {}. The previous Index is kept.",
            arg_text(&message.args, "problem")
        ),
        "update-notify-succeeded" | "update-notify-succeeded-server" => {
            update_notice(message, "finished")
        }
        "update-notify-failed" | "update-notify-failed-server" => {
            update_notice(message, "failed")
        }
        "update-notify-cancelled" | "update-notify-cancelled-server" => {
            update_notice(message, "was cancelled")
        }
        "sidebar-last-synced" => format!("synced {age} {unit} ago"),
        "sidebar-sync-failed" => "sync failed".into(),
        "sidebar-syncing" => format!("syncing {}%", arg_text(&message.args, "percent")),
        "status-selection" => format!(
            "{count} selected ({})",
            size_text(Some(arg_number(&message.args, "size")))
        ),
        "chip-custom-edit-in-query" => format!(
            "The {} filter is custom: edit it in the Query.",
            arg_text(&message.args, "chip")
        ),
        "chip-invalid-value" => format!(
            "\"{}\" is not a valid value for {}.",
            arg_text(&message.args, "value"),
            arg_text(&message.args, "chip")
        ),
        "action-disabled-no-remap" => format!(
            "No Remap rule maps {} to a local path.",
            arg_text(&message.args, "path")
        ),
        "action-disabled-path-missing" => {
            format!("{} no longer exists.", arg_text(&message.args, "path"))
        }
        "action-disabled-path-unreachable" => {
            format!("{} cannot be reached.", arg_text(&message.args, "path"))
        }
        "action-disabled-unsupported" => "Not available on this system.".into(),
        "action-disabled-several-folders" => "The Explorer menu needs files in one folder.".into(),
        "action-checking-path" => "Checking that the file exists\u{2026}".into(),
        "action-disabled-no-content-permission" => "Content search permission is needed.".into(),
        "action-error-not-found" => "The file no longer exists.".into(),
        "action-error-permission-denied" => "Permission denied.".into(),
        "action-error-no-handler" => "No application is registered to open this file.".into(),
        "action-error-failed" => "The file could not be opened.".into(),
        "action-error-copy-failed" => "The clipboard is not available.".into(),
        "settings-servers-error-invalid-url" => "Not a valid http(s) URL.".into(),
        "settings-servers-error-invalid-credentials" => "Wrong user name or password.".into(),
        "settings-servers-error-too-many-attempts" => format!(
            "Too many attempts. Try again in {} seconds.",
            arg_text(&message.args, "retry_after")
        ),
        "settings-servers-error-unreachable" => "Server unreachable.".into(),
        "settings-servers-error-certificate-changed" => CERTIFICATE_CHANGED.into(),
        "settings-servers-error-sso-cancelled" => "SSO sign-in was cancelled.".into(),
        "settings-servers-error-sso-timed-out" => {
            "SSO sign-in timed out: the browser did not finish in time.".into()
        }
        "settings-servers-error-sso-unavailable" => {
            "This Server has no SSO sign-in configured.".into()
        }
        "settings-servers-error-sso-refused" => {
            "The SSO provider or the Server refused the sign-in.".into()
        }
        "settings-servers-error-guest-access-off" => {
            "This Server no longer lets you in without an account.".into()
        }
        "settings-servers-error-server" => "The Server answered with an error.".into(),
        "settings-servers-error-revoke-failed" => {
            "Could not revoke the API token on the Server.".into()
        }
        "settings-remap-first-match-wins" => "The first matching rule wins".into(),
        "settings-remap-error-from-empty" => "The Published path is empty".into(),
        "settings-remap-error-from-not-absolute" => "The Published path must start with /".into(),
        "settings-remap-error-to-empty" => "The target is empty".into(),
        "settings-remap-error-to-malformed" => {
            "The target must be an absolute path on this machine".into()
        }
        "settings-remap-warning-target-missing" => {
            "This folder does not exist on this computer".into()
        }
        "settings-remap-warning-target-unreachable" => {
            "This folder could not be checked".into()
        }
        "ui-settings-remap" => "Remap rules".into(),
        "ui-settings-remap-from" => "Published path".into(),
        "ui-settings-remap-to" => "Target on this machine".into(),
        "ui-settings-remap-add" => "Add rule".into(),
        "ui-settings-remap-test" => "Test a path".into(),
        "ui-settings-remap-no-match" => "No rule matches".into(),
        "ui-settings-remap-import" => "Import suggested rules".into(),
        "ui-settings-remap-suggestions" => "Suggested rules".into(),
        "ui-settings-remap-present" => "already a rule".into(),
        "ui-settings-remap-no-suggestions" => "The Server suggests no rules".into(),
        "ui-settings-remap-remove" => "Remove".into(),
        "ui-settings-remap-move-up" => "Move up".into(),
        "ui-settings-remap-move-down" => "Move down".into(),
        "ui-settings-remap-cancel" => "Cancel".into(),
        "ui-settings-remap-from-example" => "/mnt/tank/media".into(),
        "ui-settings-remap-test-placeholder" => "/published/path/to/file.txt".into(),
        "ui-settings-remap-matched" => "matched".into(),
        "ui-settings-remap-fetching" => "Fetching the suggested rules\u{2026}".into(),
        "ui-settings-remap-matched-rule" => {
            format!("Matched rule {}", arg_text(&message.args, "number"))
        }
        "ui-settings-remap-config-error" => format!(
            "Rule {} in the config file: {}",
            arg_text(&message.args, "number"),
            arg_text(&message.args, "reason")
        ),
        "ui-settings-remap-import-selected" => "Add the selected rules".into(),
        "settings-remap-error-suggestions-not-signed-in" => {
            "You are not signed in to this Server: sign in again.".into()
        }
        "settings-remap-error-suggestions-unreachable" => "The Server could not be reached.".into(),
        "settings-remap-error-suggestions-status" => format!(
            "The Server answered with status {}.",
            arg_text(&message.args, "status")
        ),
        "settings-servers-sync-delete-failed" => format!(
            "The Synced index of \"{}\" could not be deleted.",
            arg_text(&message.args, "database")
        ),
        "settings-category-general" => "General".into(),
        "settings-category-general-note" => "Appearance, History and how this app behaves.".into(),
        "settings-category-general-guest-note" => "These settings are kept in this browser only.".into(),
        "settings-category-indexed-folders" => "Indexed folders".into(),
        "settings-category-indexed-folders-note" => "The folders and Databases that are searched.".into(),
        "settings-category-web-links" => "Opening files".into(),
        "settings-category-web-links-note" => "Open a file in a browser or on this computer.".into(),
        "settings-category-account" => "Account".into(),
        "settings-category-account-note" => "Your sign-in, API tokens and saved searches.".into(),
        "settings-category-server" => "Server".into(),
        "settings-category-server-note" => "Users, who sees what, and Guests.".into(),
        "settings-category-what-you-can-search" => "What you can search".into(),
        "settings-category-what-you-can-search-note" => "The folders you can search and whether you may open them.".into(),
        "settings-category-what-guests-see" => "What guests see".into(),
        "settings-category-what-guests-see-note" => "What you can search without signing in, and what signing in adds.".into(),
        "settings-category-sign-in" => "Sign in".into(),
        "settings-category-sign-in-note" => "Sign in to see more and keep your settings.".into(),
        "settings-web-links-error-invalid-prefix" => "Enter an absolute path such as /media".into(),
        "settings-web-links-error-invalid-url" => {
            "Enter an http or https address without ? or #".into()
        }
        "settings-web-links-error-duplicate-prefix" => {
            "Another link already uses this path".into()
        }
        "settings-web-links-remove" => "Remove web link".into(),
        "settings-web-links-remove-question" => format!(
            "Remove the web link for {}?",
            arg_text(&message.args, "prefix")
        ),
        "settings-web-links-error-store" => "The links could not be saved".into(),
        "settings-web-links-error-load" => "The links could not be loaded".into(),
        "ui-wizard-title-add" => "Add a folder".into(),
        "ui-wizard-title-edit" => "Edit a folder".into(),
        "ui-wizard-step-folder" => "Folder".into(),
        "ui-wizard-step-where" => "Where it shows".into(),
        "ui-wizard-step-skip" => "What to skip".into(),
        "ui-wizard-step-web-link" => "Web link".into(),
        "ui-wizard-new-database" => "New Database".into(),
        "ui-wizard-truncated" => "The list is cut off. Type the path to go further.".into(),
        "ui-wizard-entry-symlink" => "symlink".into(),
        "ui-wizard-entry-hidden" => "hidden".into(),
        "ui-wizard-preset-git" => ".git".into(),
        "ui-wizard-preset-node-modules" => "node_modules".into(),
        "ui-wizard-preset-caches" => "caches".into(),
        "ui-wizard-preset-thumbnails" => "thumbnails".into(),
        "ui-wizard-sample-skipped" => format!(
            "{} of the listed folders would be skipped.",
            arg_text(&message.args, "count")
        ),
        "ui-wizard-link-replaces" => {
            "The list already has a link for this path: Finish replaces its address.".into()
        }
        "settings-wizard-browse-not-found" => "That folder does not exist on the Server.".into(),
        "settings-wizard-browse-not-a-directory" => "That is a file, not a folder.".into(),
        "settings-wizard-browse-permission-denied" => {
            "The Server may not read that folder.".into()
        }
        "settings-wizard-browse-invalid-path" => "Enter an absolute path on the Server.".into(),
        "settings-wizard-browse-failed" => "The folder could not be listed.".into(),
        "settings-wizard-reason-folder-none" => "Choose a folder first.".into(),
        "settings-wizard-reason-folder-loading" => "The folder is being listed.".into(),
        "settings-wizard-reason-databases-loading" => {
            "The Server's Databases are being listed.".into()
        }
        "settings-wizard-reason-source-missing" => "That Database no longer exists.".into(),
        "settings-wizard-reason-name-empty" => "Name the new Database.".into(),
        "settings-wizard-reason-name-taken" => "A Database of that name exists.".into(),
        "settings-wizard-reason-published-empty" => "Enter the path people will see.".into(),
        "settings-wizard-reason-published-relative" => "The path people see starts with /.".into(),
        "settings-wizard-reason-published-invalid" => {
            "That path has an empty part or a . or .. part.".into()
        }
        "settings-wizard-reason-published-duplicate" => {
            "Another folder of this Database already shows under that path.".into()
        }
        "settings-wizard-reason-web-link-prefix" => "The web link's path is not valid.".into(),
        "settings-wizard-reason-web-link-url" => "The web link's address is not valid.".into(),
        "settings-wizard-reason-web-links-loading" => "The web links are being loaded.".into(),
        "settings-wizard-reason-web-links-failed" => {
            "The web links could not be loaded.".into()
        }
        "settings-wizard-reason-web-links-saving" => {
            "The web links are being saved. Try again in a moment.".into()
        }
        "settings-wizard-error-root-gone" => {
            "The folder you are editing is no longer in this Database.".into()
        }
        "settings-wizard-server-problem" => format!(
            "The Server refused it: {}",
            arg_text(&message.args, "problem")
        ),
        "settings-servers-token-in-file" => {
            "No OS keychain: the API token is kept in a private file.".into()
        }
        "settings-error-duplicate-database-name" => format!(
            "Another Database is already named \"{}\".",
            arg_text(&message.args, "name")
        ),
        "settings-servers-error-store-secret" => match arg_text(&message.args, "url") {
            url if !url.is_empty() => format!(
                "The API token for {url} could not be stored, so you are not signed in to it."
            ),
            _ => "The API token could not be stored, so you are not signed in.".into(),
        },
        "settings-error-config-write-failed" => {
            "The config file could not be written. Nothing was saved.".into()
        }
        "settings-error-config-invalid"
        | "settings-error-database-name-invalid"
        | "settings-error-transform-invalid" => arg_text(&message.args, "problem"),
        "settings-error-external-config-invalid" => {
            "The config file changed on disk but is not valid TOML. It was not reloaded.".into()
        }
        "settings-error-no-roots" => "Add at least one Root.".into(),
        "settings-error-scan-path-empty" => "The Scan path is empty.".into(),
        "settings-error-scan-path-relative" => "The Scan path must be absolute.".into(),
        "settings-error-published-path-empty" => "The Published path is empty.".into(),
        "settings-error-published-path-relative" => {
            "The Published path must be absolute.".into()
        }
        "settings-error-published-path-duplicate" => {
            "Another Root of this Database has the same Published path.".into()
        }
        "settings-error-glob-invalid" => format!(
            "Invalid exclusion pattern \"{}\": {}",
            arg_text(&message.args, "glob"),
            arg_text(&message.args, "problem")
        ),
        "settings-error-global-exclusion-invalid" => format!(
            "Invalid exclusion pattern \"{}\": {}",
            arg_text(&message.args, "pattern"),
            arg_text(&message.args, "problem")
        ),
        "settings-global-exclusions-hint" => "Applies at the next Update.".into(),
        "settings-global-exclusions-not-loaded" => {
            "The Server's list is not loaded yet, so the pattern cannot be added.".into()
        }
        "settings-databases-managed-seed" | "settings-global-exclusions-managed-seed" => {
            "Set by the seed file; changes here would be overwritten.".into()
        }
        "settings-databases-managed-env" | "settings-global-exclusions-managed-env" => {
            "Set by an environment variable; changes here would be overwritten.".into()
        }
        "settings-databases-schedule-managed-seed" => {
            "The schedule is set by the seed file; changes here would be overwritten.".into()
        }
        "settings-databases-schedule-managed-env" => {
            "The schedule is set by an environment variable; changes here would be overwritten."
                .into()
        }
        // TODO(fluent)
        "settings-schedule-unavailable" => {
            "This system has no scheduler the Update timer could use.".into()
        }
        "settings-schedule-error-invalid-time" => "Enter the time as HH:MM, for example 03:00.".into(),
        "settings-schedule-error-invalid-interval" => {
            "Enter the interval as a number of hours.".into()
        }
        "settings-schedule-error-interval-not-divisor" => format!(
            "The interval must divide 24: {}.",
            arg_text(&message.args, "allowed")
        ),
        "settings-schedule-error-failed" => format!(
            "The timer could not be changed: {}",
            arg_text(&message.args, "problem")
        ),
        "settings-databases-transform-needs-update" => {
            "A change of Transform needs a full Update.".into()
        }
        "settings-close-question" => "Save your changes before closing?".into(),
        "settings-footer-saving" => "Saving, then closing…".into(),
        "settings-pending-database" => format!("Database {}", arg_text(&message.args, "name")),
        "settings-pending-history-limit" => "History limit".into(),
        "settings-pending-network-limit" => "Thumbnail size limit".into(),
        "settings-pending-schedule" => "The schedule".into(),
        "settings-pending-mount-limit" => "A thumbnail size limit for a mount".into(),
        "settings-pending-public-url" => format!("The Public URL of {}", arg_text(&message.args, "server")),
        "settings-pending-global-exclusion" => "A new Global exclusion".into(),
        "settings-pending-server-global-exclusion" => format!("A new Global exclusion on {}", arg_text(&message.args, "server")),
        "settings-pending-web-link" => {
            format!("A Web link on {}", arg_text(&message.args, "server"))
        }
        "settings-pending-remap-rule" => format!("A Remap rule for {}", arg_text(&message.args, "server")),
        "settings-pending-remap-suggestions" => format!("The suggested Remap rules of {} on {}", arg_text(&message.args, "database"), arg_text(&message.args, "server")),
        "settings-pending-database-form" => format!("The Database form for {}", arg_text(&message.args, "server")),
        "settings-pending-access-rule-form" => format!("The Access rule form for {}", arg_text(&message.args, "server")),
        "settings-pending-new-user" => format!("The new User form for {}", arg_text(&message.args, "server")),
        "settings-pending-password-reset" => format!("The new password for {} on {}", arg_text(&message.args, "name"), arg_text(&message.args, "server")),
        "settings-pending-unwritten" => "Changes that could not be written".into(),
        "settings-history-error-limit" => "Enter a number from 0 to 1000.".into(),
        "settings-thumbnails-error-limit" => "Enter a size from 1 to 10000 MB.".into(),
        "settings-thumbnails-error-mount" => "Enter the path of the mount.".into(),
        "settings-databases-error-name" => "Give the Database a name.".into(),
        "settings-databases-error-remap" => {
            "A suggested Remap rule needs both a prefix and a target.".into()
        }
        "settings-admin-error-unreachable" => "The Server could not be reached.".into(),
        "settings-admin-error-not-signed-in" => {
            "You are not signed in to this Server: sign in again.".into()
        }
        "settings-admin-error-not-allowed" => "Only the Admin may do this.".into(),
        "settings-admin-error-user-exists" => "A User with that name exists.".into(),
        "settings-admin-error-database-exists" => "A Database with that name exists.".into(),
        "settings-admin-error-update-running" => {
            "An Update of this Database is queued or running.".into()
        }
        "settings-admin-error-exclude-managed" => {
            "The Global exclusions are set by the seed file or an environment variable, so \
             they cannot be changed here."
                .into()
        }
        "settings-admin-error-database-busy" => {
            "Another change of this Database is running; try again in a moment.".into()
        }
        "settings-admin-error-admin-protected" => "The Admin cannot be changed this way.".into(),
        "settings-admin-error-guest-access-locked" => "Guest access is set by the seed file or \
             an environment variable, so it cannot be changed here."
            .into(),
        "settings-guest-access-locked" => "Set by the seed file or an environment variable, so \
             it cannot be changed here."
            .into(),
        "settings-guest-access-no-rules" => {
            "Guest can see nothing yet. Add Access rules for the Guest below.".into()
        }
        "settings-public-url-hint" => {
            "Used in links you copy. Leave empty to use the address in your browser.".into()
        }
        "settings-public-url-locked" => "Set by the seed file or an environment variable, so \
             it cannot be changed here."
            .into(),
        "settings-public-url-warning-http" => {
            "Links over http can't be copied with one click on other machines.".into()
        }
        "settings-admin-error-public-url-locked" => {
            "The Public URL is set by the seed file or an environment variable, so it cannot \
             be changed here."
                .into()
        }
        "settings-admin-error-public-url-not-a-url" => {
            "That is not a complete address. Write it like https://example.com/files.".into()
        }
        "settings-admin-error-public-url-scheme" => {
            "The address must start with http:// or https://.".into()
        }
        "settings-admin-error-public-url-query-or-fragment" => {
            "The address must not have a query (?) or a fragment (#).".into()
        }
        "settings-admin-error-not-found" => "The Server does not know that User.".into(),
        "settings-admin-error-invalid" => "The Server did not accept that.".into(),
        "settings-admin-error-server" => "The Server answered with an error.".into(),
        "settings-admin-error-name-empty" => "Give the new User a name.".into(),
        "settings-admin-error-password-empty" => "Give the password.".into(),
        "settings-access-error-database" => "Choose a Database for the rule.".into(),
        "settings-access-error-path" => {
            "The path must be absolute, with / separators (for example /srv/pub).".into()
        }
        "settings-access-managed-seed" => {
            "This User's rules are set by the seed file; changes here would be overwritten."
                .into()
        }
        "settings-access-managed-env" => {
            "This User's rules are set by an environment variable; changes here would be \
             overwritten."
                .into()
        }
        "settings-access-deny-inside-allow" => format!(
            "Denied inside the allowed {}.",
            arg_text(&message.args, "allow")
        ),
        "settings-access-deny-inside-database-allow" => {
            "Denied inside an allow of the whole Database.".into()
        }
        "settings-access-allow-has-deny" => "Some of this is denied by another rule.".into(),
        "settings-access-allow-overridden" => format!(
            "Overridden: {} is denied.",
            arg_text(&message.args, "deny")
        ),
        "settings-access-allow-overridden-database" => {
            "Overridden: the whole Database is denied.".into()
        }
        "settings-users-managed-seed" => {
            "Set by the seed file; changes here would be overwritten.".into()
        }
        "settings-users-managed-env" => {
            "Set by an environment variable; changes here would be overwritten.".into()
        }
        "settings-users-exists-managed-seed" => {
            "This User comes from the seed file and would be created again on restart.".into()
        }
        "settings-users-exists-managed-env" => {
            "This User comes from an environment variable and would be created again on restart."
                .into()
        }
        "settings-error-roots-overlap" => format!(
            "This Root overlaps the Root {}.",
            arg_text(&message.args, "other")
        ),
        "settings-databases-warning-one-filesystem-off" => {
            "Without \"stay on one filesystem\", mounted filesystems such as /proc are indexed too."
                .into()
        }
        "settings-databases-schedule-help" => {
            "Leave it empty to update only by hand. Write every 30m, every 6h or every 1d, or a cron expression of five fields in UTC: 30 3 * * * is every day at 03:30 UTC, 0 */4 * * 1-5 every 4 hours on weekdays."
                .into()
        }
        "settings-databases-exclude-help" => {
            "Patterns as in .gitignore: node_modules skips that name at any depth, /build only at the top of the Root, and a trailing / matches folders only."
                .into()
        }
        "settings-databases-published-path-help" => {
            "The path shown to users. Leave it as the Scan path unless the files are mounted elsewhere for users, for example in a container or on a NAS."
                .into()
        }
        other => other.to_string(),
    }
}

/// One line about a Server's connection test; empty before any test.
// TODO(settings-window/16 later pass): Fluent catalogs.
pub fn connection_text(status: &ConnectionStatus) -> String {
    match status {
        ConnectionStatus::Untested => String::new(),
        ConnectionStatus::Testing => "Testing\u{2026}".into(),
        ConnectionStatus::Reachable(info) => {
            // a guest Server has no user name
            let who = if info.username.is_empty() {
                "the Guest"
            } else {
                &info.username
            };
            match &info.version {
                Some(v) => format!("Connected as {who} (Server {v})"),
                None => format!("Connected as {who}"),
            }
        }
        ConnectionStatus::Failed(ConnectionFailure::Unreachable) => "Server unreachable".into(),
        ConnectionStatus::Failed(ConnectionFailure::Unauthorized) => {
            "Sign-in expired: sign in again".into()
        }
    }
}

/// The status area's notice: the unreachable-Sources warning, the 429 wait, the 401
/// "sign in again" and the "Database is no longer available" notice,
/// whichever the model reports, side by side.
pub fn notice_text(view: &locate64_core::search_window::ViewState) -> String {
    [
        &view.warning,
        &view.rate_limited,
        &view.sign_in_again,
        &view.source_gone,
    ]
    .into_iter()
    .flatten()
    .map(message_text)
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// The title of a Server row in Settings.
pub fn server_title(url: &str, username: &str, signed_in: bool, guest: bool) -> String {
    if guest {
        return format!("{url} (Guest)");
    }
    let signed_out = if signed_in { "" } else { " - signed out" };
    format!("{url} ({username}){signed_out}")
}

/// The question of the removal confirmation.
pub fn remove_prompt(url: &str) -> String {
    format!("Remove {url}?")
}

/// The label of the Add Server dialog's submit button.
pub fn sign_in_button_text(pending: bool) -> &'static str {
    if pending {
        "Signing in\u{2026}"
    } else {
        "Sign in"
    }
}

/// The button that confirms stopping a long Update, in both windows.
// TODO(fluent)
pub const STOP_CONFIRM_TEXT: &str = "Stop the Update";
/// The button that keeps a long Update running.
// TODO(fluent)
pub const STOP_KEEP_TEXT: &str = "Keep running";

/// The question of the Stop confirmation of a long Update.
// TODO(fluent)
pub fn stop_prompt(database: &str) -> String {
    format!(
        "Stop the Update of {database}? It has been running for a while; its scan is discarded and the previous Index is kept."
    )
}

/// The question of the Database removal confirmation.
pub fn database_removal_prompt(name: &str) -> String {
    if name.trim().is_empty() {
        return "Remove this Database? It is removed from the config at once.".into();
    }
    format!("Remove the Database \"{name}\"? It is removed from the config at once.")
}
