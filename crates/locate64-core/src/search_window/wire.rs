//! The JSON shape of view settings and Saved searches, shared by every host
//! (the native GUI's files, the Server's account Saved searches, the web UI).

use super::{Column, SavedSearch, SavedSearchStore, ViewMode, ViewSettings};
use crate::search::{Direction, Order, SortKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use serde_json::{Value, json};

fn view_name(view: ViewMode) -> &'static str {
    match view {
        ViewMode::Details => "details",
        ViewMode::List => "list",
        ViewMode::Thumbnails => "thumbnails",
    }
}

pub(crate) fn column_name(column: Column) -> &'static str {
    match column {
        Column::Name => "name",
        Column::Path => "path",
        Column::Size => "size",
        Column::Modified => "modified",
        Column::Created => "created",
        Column::Ext => "ext",
        Column::Type => "type",
        Column::Flags => "flags",
    }
}

fn view_from_name(name: &str) -> Option<ViewMode> {
    match name {
        "details" => Some(ViewMode::Details),
        "list" => Some(ViewMode::List),
        "thumbnails" => Some(ViewMode::Thumbnails),
        _ => None,
    }
}

pub(crate) fn column_from_name(name: &str) -> Option<Column> {
    match name {
        "name" => Some(Column::Name),
        "path" => Some(Column::Path),
        "size" => Some(Column::Size),
        "modified" => Some(Column::Modified),
        "created" => Some(Column::Created),
        "ext" => Some(Column::Ext),
        "type" => Some(Column::Type),
        "flags" => Some(Column::Flags),
        _ => None,
    }
}

fn sort_to_json(sort: Order) -> Value {
    match sort {
        Order::Ranked => json!("ranked"),
        Order::By(key, direction) => {
            json!({"key": key.wire_name(), "direction": direction.wire_name()})
        }
    }
}

fn sort_from_json(value: &Value) -> Order {
    let key = value["key"].as_str().and_then(SortKey::from_wire_name);
    let direction = value["direction"]
        .as_str()
        .and_then(Direction::from_wire_name);
    match (key, direction) {
        (Some(key), Some(direction)) => Order::By(key, direction),
        _ => Order::Ranked,
    }
}

/// The JSON object stored for `settings`.
pub fn view_settings_to_json(settings: &ViewSettings) -> Value {
    json!({
        "view": view_name(settings.view),
        "optional_columns": settings.optional_columns.iter().map(|&c| column_name(c)).collect::<Vec<_>>(),
        "sort": sort_to_json(settings.sort),
        "preview_open": settings.preview_open,
        "preview_width": settings.preview_width,
        "thumbnail_size": settings.thumbnail_size,
    })
}

/// The settings in a stored JSON object. Fields that are missing or not
/// understood take their defaults and sizes are clamped; `None` when `value`
/// is not an object.
pub fn view_settings_from_json(value: &Value) -> Option<ViewSettings> {
    let object = value.as_object()?;
    let defaults = ViewSettings::default();
    let view = object
        .get("view")
        .and_then(Value::as_str)
        .and_then(view_from_name)
        .unwrap_or(defaults.view);
    let optional_columns = object
        .get("optional_columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().and_then(column_from_name))
        .collect();
    let number = |name: &str, default: u32| {
        object
            .get(name)
            .and_then(Value::as_u64)
            .map_or(default, |n| u32::try_from(n).unwrap_or(u32::MAX))
    };
    Some(
        ViewSettings {
            view,
            optional_columns,
            sort: object.get("sort").map_or(Order::Ranked, sort_from_json),
            preview_open: object
                .get("preview_open")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.preview_open),
            preview_width: number("preview_width", defaults.preview_width),
            thumbnail_size: number("thumbnail_size", defaults.thumbnail_size),
        }
        .sanitized(),
    )
}

/// The body of a Saved search as stored (a file entry, or `POST`/`PUT
/// /api/v1/saved-searches`): `{name, query, view_settings}`.
pub fn saved_search_to_json(search: &SavedSearch) -> Value {
    json!({
        "name": search.name,
        "query": search.query,
        "view_settings": view_settings_to_json(&search.settings),
    })
}

/// A Saved search of `store` from its JSON (`id` is the Server's, when it
/// has one). `None` without a name. Missing view settings are the defaults.
pub fn saved_search_from_json(
    store: SavedSearchStore,
    value: &Value,
    id: Option<i64>,
) -> Option<SavedSearch> {
    Some(SavedSearch {
        name: value["name"].as_str()?.to_string(),
        store,
        query: value["query"].as_str().unwrap_or_default().to_string(),
        settings: view_settings_from_json(&value["view_settings"]).unwrap_or_default(),
        id,
    })
}

// The model's own serde JSON is this shape too, so a host sending events and
// reading view state sees what the stores and the Server API hold.

impl Serialize for ViewMode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(view_name(*self))
    }
}

impl<'de> Deserialize<'de> for ViewMode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<ViewMode, D::Error> {
        let name = String::deserialize(d)?;
        view_from_name(&name).ok_or_else(|| D::Error::custom(format!("unknown view {name:?}")))
    }
}

impl Serialize for Column {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(column_name(*self))
    }
}

impl<'de> Deserialize<'de> for Column {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Column, D::Error> {
        let name = String::deserialize(d)?;
        column_from_name(&name).ok_or_else(|| D::Error::custom(format!("unknown column {name:?}")))
    }
}

impl Serialize for Order {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        sort_to_json(*self).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Order {
    /// What [`Order`]'s `Serialize` writes: `"ranked"` or `{key, direction}`;
    /// anything else is Ranked.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Order, D::Error> {
        Ok(sort_from_json(&Value::deserialize(d)?))
    }
}

impl Serialize for ViewSettings {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        view_settings_to_json(self).serialize(s)
    }
}

impl<'de> Deserialize<'de> for ViewSettings {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<ViewSettings, D::Error> {
        view_settings_from_json(&Value::deserialize(d)?)
            .ok_or_else(|| D::Error::custom("view settings must be an object"))
    }
}

impl<'de> Deserialize<'de> for SavedSearch {
    /// The wire body (`name`, `query`, `view_settings`, read by
    /// [`saved_search_from_json`]) plus `store` (default `Local`) and `id`.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<SavedSearch, D::Error> {
        let value = Value::deserialize(d)?;
        let store = match value.get("store") {
            None | Some(Value::Null) => SavedSearchStore::default(),
            Some(store) => SavedSearchStore::deserialize(store).map_err(D::Error::custom)?,
        };
        let id = value.get("id").and_then(Value::as_i64);
        saved_search_from_json(store, &value, id)
            .ok_or_else(|| D::Error::custom("a Saved search needs a name"))
    }
}
