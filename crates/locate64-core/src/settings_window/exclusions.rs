//! The Global exclusions block of the Databases section (ADR-0011).
//!
//! The list is the top-level `exclude` array of the config file. Like Remap
//! rules it acts at once and is written to the config file directly, not on
//! Apply. A pattern is checked with the core compile function; an invalid one
//! is not written and the block says why.

use super::set_value;
use crate::exclude::compile_exclusions;
use crate::message::{Message, MessageArg};
use toml_edit::{Array, DocumentMut, Item, Value};

/// The common development folders "Add common development folders" appends.
pub const GLOBAL_EXCLUDE_PRESET: [&str; 13] = [
    "node_modules/",
    ".git/",
    ".hg/",
    ".svn/",
    "__pycache__/",
    ".venv/",
    ".tox/",
    ".mypy_cache/",
    ".pytest_cache/",
    ".gradle/",
    ".next/",
    ".nuxt/",
    ".terraform/",
];

/// The Global exclusions block.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct GlobalExclusionsView {
    /// The patterns in order.
    pub patterns: Vec<String>,
    /// What is wrong with the last pattern tried, or with a pattern of the
    /// list as the file has it.
    pub error: Option<Message>,
    /// The text of the add field: what was typed, emptied once a pattern is
    /// added, kept while its error shows.
    pub add_text: String,
    /// "Applies at the next Update".
    pub hint: Message,
    /// Whether "Update all now" can be used (no config write in flight).
    pub update_all_enabled: bool,
}

/// The patterns of the top-level list in `doc`.
pub(super) fn read(doc: &DocumentMut) -> Vec<String> {
    string_array(doc.get("exclude"))
}

/// The strings of an array item (none when it is missing or not an array).
pub(super) fn string_array(item: Option<&Item>) -> Vec<String> {
    item.and_then(Item::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Appends the entries `list` does not have yet, in order (exact text).
/// Whether anything was appended.
pub(super) fn append_missing<S: AsRef<str>>(
    list: &mut Vec<String>,
    entries: impl IntoIterator<Item = S>,
) -> bool {
    let before = list.len();
    for e in entries {
        let e = e.as_ref();
        if !list.iter().any(|p| p == e) {
            list.push(e.to_string());
        }
    }
    list.len() != before
}

/// Writes the list into `doc`; an empty list leaves no key. An existing array
/// is edited in place, so its comments and the formatting of the values that
/// stay survive.
pub(super) fn write(doc: &mut DocumentMut, patterns: &[String]) {
    if patterns.is_empty() {
        doc.remove("exclude");
        return;
    }
    let Some(array) = doc.get_mut("exclude").and_then(Item::as_array_mut) else {
        let array: Array = patterns.iter().map(String::as_str).collect();
        set_value(doc.as_table_mut(), "exclude", Value::Array(array));
        return;
    };
    for i in (0..array.len()).rev() {
        let keep = array
            .get(i)
            .and_then(Value::as_str)
            .is_some_and(|s| patterns.iter().any(|p| p == s));
        if !keep {
            array.remove(i);
        }
    }
    for p in patterns {
        if !array.iter().any(|v| v.as_str() == Some(p)) {
            array.push(p.as_str());
        }
    }
}

/// The message for a pattern that does not compile.
pub(super) fn invalid(pattern: String, problem: String) -> Message {
    Message {
        id: "settings-error-global-exclusion-invalid",
        args: vec![
            ("pattern", MessageArg::Text(pattern)),
            ("problem", MessageArg::Text(problem)),
        ],
    }
}

/// `patterns` plus `pattern`, or why it cannot be added; `None` when it is
/// blank or already there.
pub(super) fn with_pattern(
    patterns: &[String],
    pattern: &str,
) -> Result<Option<Vec<String>>, Message> {
    let pattern = pattern.trim();
    if pattern.is_empty() || patterns.iter().any(|p| p == pattern) {
        return Ok(None);
    }
    compile_exclusions(&[pattern]).map_err(|e| invalid(e.pattern, e.message))?;
    let mut out = patterns.to_vec();
    out.push(pattern.to_string());
    Ok(Some(out))
}

/// `patterns` with the preset entries that are missing appended; `None` when
/// nothing is missing.
pub(super) fn with_preset(patterns: &[String]) -> Option<Vec<String>> {
    let mut out = patterns.to_vec();
    append_missing(&mut out, GLOBAL_EXCLUDE_PRESET).then_some(out)
}
