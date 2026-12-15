//! Filter chips: a projection of the parsed Query, and minimal text edits that
//! set or clear one modifier. There is no parser here: chips read the core
//! [`Query`] AST and its byte ranges.

use crate::query::{Expr, Modifier, ModifierName, ModifierValue, Query};
use std::ops::Range;

/// A filter chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Chip {
    /// `type:`
    Type,
    /// `size:`
    Size,
    /// `modified:`
    Modified,
    /// `ext:`
    Ext,
    /// `created:`
    Created,
    /// `path:`
    Path,
    /// `regex:`
    Regex,
    /// A bare `case:`
    Case,
    /// `fold:off`
    Fold,
}

impl Chip {
    /// Every chip, in display order.
    pub const ALL: [Chip; 9] = [
        Chip::Type,
        Chip::Size,
        Chip::Modified,
        Chip::Ext,
        Chip::Created,
        Chip::Path,
        Chip::Regex,
        Chip::Case,
        Chip::Fold,
    ];

    /// Whether the chip is shown without "+ filter".
    pub fn is_always_shown(self) -> bool {
        matches!(self, Chip::Type | Chip::Size | Chip::Modified | Chip::Ext)
    }

    /// The modifier name the chip writes.
    pub fn as_str(self) -> &'static str {
        self.modifier().as_str()
    }

    /// Example values for the chip's editor to show while it is empty, `|`
    /// between alternatives as in the Query docs; empty for a toggle chip.
    pub fn example(self) -> &'static str {
        match self {
            Chip::Type => "file | dir | link",
            Chip::Size => ">10M | 1G..4G",
            Chip::Modified | Chip::Created => "7d | 2024-03 | >2024-01-15",
            Chip::Ext => "jpg,png",
            Chip::Path => "/srv/media",
            Chip::Regex => r"^IMG_\d+\.jpg$",
            Chip::Case | Chip::Fold => "",
        }
    }

    fn modifier(self) -> ModifierName {
        match self {
            Chip::Type => ModifierName::Type,
            Chip::Size => ModifierName::Size,
            Chip::Modified => ModifierName::Modified,
            Chip::Ext => ModifierName::Ext,
            Chip::Created => ModifierName::Created,
            Chip::Path => ModifierName::Path,
            Chip::Regex => ModifierName::Regex,
            Chip::Case => ModifierName::Case,
            Chip::Fold => ModifierName::Fold,
        }
    }
}

/// What a chip shows.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum ChipState {
    /// The Query has no such modifier.
    Unset,
    /// The Query has exactly one, at the top level; its value text without
    /// quotes (empty for a bare `case:`, `off` for `fold:off`).
    Set(String),
    /// The Query has modifiers of this kind that the chip cannot represent
    /// (under `OR`, negated, in a group, repeated, or `case:term`). Edit them
    /// in the Query.
    Custom,
}

/// A shown chip.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ChipView {
    /// The chip.
    pub chip: Chip,
    /// Its state.
    pub state: ChipState,
}

/// The Query's modifiers for one chip.
enum Found<'a> {
    None,
    /// Exactly one, at the top level, in a form the chip represents.
    Sole(&'a Modifier),
    Custom,
}

fn find(query: &Query, chip: Chip) -> Found<'_> {
    let name = chip.modifier();
    let Some(root) = query.expr() else {
        return Found::None;
    };
    let mut total = 0;
    root.for_each_modifier(&mut |m| total += usize::from(m.name() == name));
    match top_level(root, name).as_slice() {
        _ if total == 0 => Found::None,
        [m] if total == 1 && !matches!(m.parsed(), ModifierValue::Case(Some(_))) => Found::Sole(m),
        _ => Found::Custom,
    }
}

/// What a chip shows for `query`.
pub(super) fn project(query: &Query, chip: Chip) -> ChipState {
    match find(query, chip) {
        Found::None => ChipState::Unset,
        Found::Custom => ChipState::Custom,
        Found::Sole(m) if matches!(m.parsed(), ModifierValue::FoldOff) => {
            ChipState::Set("off".into())
        }
        Found::Sole(m) => ChipState::Set(m.value().to_string()),
    }
}

/// The modifiers called `name` that are operands of the root, or the root itself.
fn top_level(root: &Expr, name: ModifierName) -> Vec<&Modifier> {
    let items: &[Expr] = match root {
        Expr::And { operands, .. } => operands,
        other => std::slice::from_ref(other),
    };
    items
        .iter()
        .filter_map(|e| match e {
            Expr::Modifier(m) if m.name() == name => Some(m),
            _ => None,
        })
        .collect()
}

/// The result of a chip edit.
pub(super) enum Outcome {
    /// The Query text and cursor (in characters) to continue with.
    Applied { text: String, cursor: usize },
    /// Nothing to change.
    Unchanged,
    /// The chip is "custom" and cannot be edited here.
    Custom,
    /// The edit would make the Query malformed.
    Invalid,
}

/// One replacement of `range` in the text.
struct Edit {
    range: Range<usize>,
    text: String,
    /// For an insertion: a cursor exactly at it moves behind the new text.
    cursor_follows: bool,
}

/// Sets the chip to `value` (a bare `case:` or `fold:off` ignores it). The
/// caller clears the chip instead when the value is empty.
pub(super) fn set(text: &str, query: &Query, chip: Chip, value: &str, cursor: usize) -> Outcome {
    let value = match chip {
        Chip::Case => String::new(),
        Chip::Fold => "off".into(),
        Chip::Ext => value
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(","),
        _ => value.trim().to_string(),
    };
    let mut edits = Vec::new();
    match find(query, chip) {
        Found::Custom => return Outcome::Custom,
        Found::Sole(_) if matches!(chip, Chip::Case | Chip::Fold) => return Outcome::Unchanged,
        Found::Sole(m) => {
            let range = m.value_range();
            let mut new = serialize(&value);
            if text[range.end..]
                .chars()
                .next()
                .is_some_and(|c| !c.is_whitespace() && c != ')')
            {
                new.push(' ');
            }
            edits.push(Edit {
                range,
                text: new,
                cursor_follows: false,
            });
        }
        Found::None => {
            if let Some(Expr::Or { range, .. }) = query.expr() {
                // Without parentheses the modifier would join the last alternative.
                edits.push(Edit {
                    range: range.start..range.start,
                    text: "(".into(),
                    cursor_follows: false,
                });
                edits.push(Edit {
                    range: range.end..range.end,
                    text: ")".into(),
                    cursor_follows: true,
                });
            }
            let gap = if text.is_empty() || text.ends_with(char::is_whitespace) {
                ""
            } else {
                " "
            };
            edits.push(Edit {
                range: text.len()..text.len(),
                text: format!("{gap}{}:{}", chip.as_str(), serialize(&value)),
                cursor_follows: true,
            });
        }
    }
    apply(text, &edits, cursor)
}

/// Removes the chip's modifier and one run of whitespace beside it.
pub(super) fn clear(text: &str, query: &Query, chip: Chip, cursor: usize) -> Outcome {
    match find(query, chip) {
        Found::Custom => Outcome::Custom,
        Found::None => Outcome::Unchanged,
        Found::Sole(m) => {
            let range = m.range();
            let after = text[range.end..].trim_start().len();
            let end = text.len() - after;
            let start = if end == range.end {
                text[..range.start].trim_end().len()
            } else {
                range.start
            };
            apply(
                text,
                &[Edit {
                    range: start..end,
                    text: String::new(),
                    cursor_follows: false,
                }],
                cursor,
            )
        }
    }
}

/// A value as Query text: quoted when it would not survive as a bare word.
fn serialize(value: &str) -> String {
    if value.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '(' | ')')) {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        value.to_string()
    }
}

/// Applies non-overlapping `edits` (ascending) and maps the character
/// `cursor` through them.
fn apply(text: &str, edits: &[Edit], cursor: usize) -> Outcome {
    let cursor_byte = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(i, _)| i);
    let mut out = String::new();
    let mut last = 0;
    let mut mapped = None;
    for edit in edits {
        out.push_str(&text[last..edit.range.start]);
        let new_start = out.len();
        if mapped.is_none() {
            let start = edit.range.start;
            let stays = cursor_byte < start
                || (cursor_byte == start && !(edit.range.is_empty() && edit.cursor_follows));
            if stays {
                // In unchanged text before this edit.
                mapped = Some(new_start - (start - cursor_byte));
            } else if cursor_byte < edit.range.end {
                // Inside replaced text: behind its replacement.
                mapped = Some(new_start + edit.text.len());
            }
        }
        out.push_str(&edit.text);
        last = edit.range.end;
    }
    out.push_str(&text[last..]);
    if out == text {
        return Outcome::Unchanged;
    }
    if Query::parse(&out).is_err() {
        return Outcome::Invalid;
    }
    let mapped = mapped.unwrap_or_else(|| out.len() - (text.len() - cursor_byte));
    let cursor = out[..mapped].chars().count();
    Outcome::Applied { text: out, cursor }
}
