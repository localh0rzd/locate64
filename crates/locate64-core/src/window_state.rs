//! The Window state: what a reload of the web window brings back, as the
//! fragment (hash) of its address.
//!
//! The fragment is readable `key=value` pairs joined by `&`, values
//! percent-encoded. A value equal to its default is left out, so a fresh
//! window has an empty fragment. There is no version: a key or value that is
//! not understood is ignored on its own and the rest applies.
//!
//! Keys: `q` Query, `src` checked Sources (comma-separated), `hit`
//! (`<database>:<published path>`), `view`, `cols`, `sort`, `preview`, `pw`,
//! `ts`, `viewer`, `cat`, `sheet` (`preview`, `sources`: the open phone sheet).

use crate::hit_link::HitLink;
use crate::link::{Decoding, encode_except, percent_decode};
use crate::search::{Direction, Order, SortKey};
use crate::search_window::wire::{column_from_name, column_name};
use crate::search_window::{Column, Sheet, SourceId, ViewMode, ViewSettings};
use crate::settings_window::SettingsCategory;

/// The state of one web window that survives a reload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowState {
    /// The Query text.
    pub query: String,
    /// The checked Sources; `None` when the default Sources are checked.
    pub sources: Option<Vec<SourceId>>,
    /// The focused Hit.
    pub hit: Option<HitLink>,
    /// The view settings: view mode, optional columns, sort, Preview and thumbnail size.
    pub view_settings: ViewSettings,
    /// The Viewer is open on the focused Hit.
    pub viewer_open: bool,
    /// The Settings dialog's category; `None` when it is not part of the state.
    pub category: Option<SettingsCategory>,
    /// The open phone sheet; `None` when none is open.
    pub sheet: Option<Sheet>,
}

fn enc(s: &str) -> String {
    encode_except(s, b"-._~/")
}

fn dec(s: &str) -> Option<String> {
    percent_decode(s, Decoding::QueryValue)
}

const ALL_VIEWS: [ViewMode; 3] = [ViewMode::Details, ViewMode::List, ViewMode::Thumbnails];

const ALL_CATEGORIES: [SettingsCategory; 7] = [
    SettingsCategory::General,
    SettingsCategory::IndexedFolders,
    SettingsCategory::WebLinks,
    SettingsCategory::Account,
    SettingsCategory::Server,
    SettingsCategory::WhatYouCanSearch,
    SettingsCategory::SignIn,
];

/// The view's name in the fragment. Not `wire::view_name`: this is the short
/// form (`thumbs`). An exhaustive `match`, so a new variant is a compile error;
/// `ALL_VIEWS` must list it too for parsing.
fn fragment_view_name(view: ViewMode) -> &'static str {
    match view {
        ViewMode::Details => "details",
        ViewMode::List => "list",
        ViewMode::Thumbnails => "thumbs",
    }
}

/// The category's name in the fragment; see `fragment_view_name`.
fn fragment_category_name(category: SettingsCategory) -> &'static str {
    match category {
        SettingsCategory::General => "general",
        SettingsCategory::IndexedFolders => "indexed-folders",
        SettingsCategory::WebLinks => "web-links",
        SettingsCategory::Account => "account",
        SettingsCategory::Server => "server",
        SettingsCategory::WhatYouCanSearch => "what-you-can-search",
        SettingsCategory::SignIn => "sign-in",
    }
}

const ALL_SHEETS: [Sheet; 2] = [Sheet::Sources, Sheet::Preview];

/// The sheet's name in the fragment; see `fragment_view_name`.
fn fragment_sheet_name(sheet: Sheet) -> &'static str {
    match sheet {
        Sheet::Preview => "preview",
        Sheet::Sources => "sources",
    }
}

fn value_of<T: Copy>(all: &[T], name_of: fn(T) -> &'static str, name: &str) -> Option<T> {
    all.iter().copied().find(|v| name_of(*v) == name)
}

fn sort_text(order: Order) -> String {
    match order {
        Order::Ranked => "ranked".to_string(),
        Order::By(key, dir) => format!("{}-{}", key.wire_name(), dir.wire_name()),
    }
}

fn parse_sort(text: &str) -> Option<Order> {
    if text == "ranked" {
        return Some(Order::Ranked);
    }
    let (key, dir) = text.split_once('-')?;
    Some(Order::By(
        SortKey::from_wire_name(key)?,
        Direction::from_wire_name(dir)?,
    ))
}

impl WindowState {
    /// The fragment (without `#`) for this state; empty when all is default.
    pub fn to_fragment(&self) -> String {
        let defaults = WindowState::default();
        let (v, d) = (&self.view_settings, &defaults.view_settings);
        let mut pairs: Vec<String> = Vec::new();
        if !self.query.is_empty() {
            pairs.push(format!("q={}", enc(&self.query)));
        }
        if let Some(sources) = self.sources.as_ref().filter(|s| !s.is_empty()) {
            let names: Vec<String> = sources.iter().map(|s| enc(s.as_str())).collect();
            pairs.push(format!("src={}", names.join(",")));
        }
        if let Some(hit) = self
            .hit
            .as_ref()
            .filter(|h| !h.database().is_empty() && !h.published_path().is_empty())
        {
            pairs.push(format!(
                "hit={}:{}",
                enc(hit.database()),
                enc(hit.published_path())
            ));
        }
        if v.view != d.view {
            pairs.push(format!("view={}", fragment_view_name(v.view)));
        }
        let cols: Vec<&str> = v
            .optional_columns
            .iter()
            .filter(|c| !c.is_default())
            .map(|c| column_name(*c))
            .collect();
        if !cols.is_empty() {
            pairs.push(format!("cols={}", cols.join(",")));
        }
        if v.sort != d.sort {
            pairs.push(format!("sort={}", sort_text(v.sort)));
        }
        if v.preview_open {
            pairs.push("preview=1".to_string());
        }
        if v.preview_width != d.preview_width {
            pairs.push(format!("pw={}", v.preview_width));
        }
        if v.thumbnail_size != d.thumbnail_size {
            pairs.push(format!("ts={}", v.thumbnail_size));
        }
        if self.viewer_open {
            pairs.push("viewer=1".to_string());
        }
        if let Some(category) = self.category {
            pairs.push(format!("cat={}", fragment_category_name(category)));
        }
        if let Some(sheet) = self.sheet {
            pairs.push(format!("sheet={}", fragment_sheet_name(sheet)));
        }
        pairs.join("&")
    }

    /// The state a fragment holds (a leading `#` is allowed). An unknown key
    /// and a value that does not parse are ignored, each on its own; the
    /// others still apply. A repeated key: the last one that parses wins.
    pub fn from_fragment(fragment: &str) -> WindowState {
        let mut state = WindowState::default();
        let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
        for pair in fragment.split('&') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            state.apply(key, value);
        }
        state.view_settings = state.view_settings.sanitized();
        state
    }

    fn apply(&mut self, key: &str, value: &str) {
        match key {
            "q" => {
                if let Some(q) = dec(value) {
                    self.query = q;
                }
            }
            "src" => {
                let names: Option<Vec<SourceId>> = value
                    .split(',')
                    .filter(|n| !n.is_empty())
                    .map(|n| dec(n).filter(|n| !n.is_empty()).map(SourceId::new))
                    .collect();
                if let Some(names) = names.filter(|n| !n.is_empty()) {
                    self.sources = Some(names);
                }
            }
            "hit" => {
                if let Some(hit) = parse_hit(value) {
                    self.hit = Some(hit);
                }
            }
            "view" => {
                if let Some(v) = value_of(&ALL_VIEWS, fragment_view_name, value) {
                    self.view_settings.view = v;
                }
            }
            "cols" => {
                let cols: Option<Vec<Column>> = value
                    .split(',')
                    .filter(|n| !n.is_empty())
                    .map(|n| column_from_name(n).filter(|c| !c.is_default()))
                    .collect();
                if let Some(cols) = cols {
                    self.view_settings.optional_columns = cols;
                }
            }
            "sort" => {
                if let Some(order) = parse_sort(value) {
                    self.view_settings.sort = order;
                }
            }
            "preview" => match value {
                "0" => self.view_settings.preview_open = false,
                "1" => self.view_settings.preview_open = true,
                _ => {}
            },
            "pw" => {
                if let Ok(n) = value.parse::<u32>() {
                    self.view_settings.preview_width = n;
                }
            }
            "ts" => {
                if let Ok(n) = value.parse::<u32>() {
                    self.view_settings.thumbnail_size = n;
                }
            }
            "viewer" => match value {
                "0" => self.viewer_open = false,
                "1" => self.viewer_open = true,
                _ => {}
            },
            "cat" => {
                if let Some(c) = value_of(&ALL_CATEGORIES, fragment_category_name, value) {
                    self.category = Some(c);
                }
            }
            "sheet" => {
                if let Some(s) = value_of(&ALL_SHEETS, fragment_sheet_name, value) {
                    self.sheet = Some(s);
                }
            }
            _ => {}
        }
    }
}

fn parse_hit(value: &str) -> Option<HitLink> {
    let (database, path) = value.split_once(':')?;
    let (database, path) = (dec(database)?, dec(path)?);
    (!database.is_empty() && !path.is_empty()).then(|| HitLink::new(database, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_view_and_category_round_trips() {
        for view in ALL_VIEWS {
            let state = WindowState {
                view_settings: ViewSettings {
                    view,
                    ..Default::default()
                },
                ..Default::default()
            };
            assert_eq!(WindowState::from_fragment(&state.to_fragment()), state);
        }
        for category in ALL_CATEGORIES {
            let state = WindowState {
                category: Some(category),
                ..Default::default()
            };
            assert_eq!(WindowState::from_fragment(&state.to_fragment()), state);
        }
    }
}
