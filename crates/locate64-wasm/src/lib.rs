//! The browser's side of the core: the search-window, settings and Error list
//! models, and the sync of Local search.
//!
//! All behaviour lives in `locate64_core`. This crate only
//! turns JSON into the model's inputs and its outputs back into JSON, so the
//! Svelte app and the native GUI drive the same model with the same events
//! and read the same view state. Time and the searcher's zone enter as
//! values the host passes in (`Platform.time_zone`, timer events).
//!
//! The logic is [`Model`], plain Rust that tests call natively;
//! [`SearchWindowModel`] is the `wasm-bindgen` wrapper around it.

pub mod sync;
mod sync_js;

use locate64_core::search_window::{
    Platform, SearchWindow, SearchWindowCommand, SearchWindowEvent, Source,
};
use locate64_core::settings_window::{
    Platform as SettingsPlatform, SettingsWindow, SettingsWindowCommand, SettingsWindowEvent,
    TRANSFORM_CHOICES,
};
use locate64_core::{
    ErrorListEvent, Hit, duration_ms_text, hit_flags_text, hit_type_text, read_error_list,
    size_text, thumbnail_bucket_for,
};
use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::prelude::*;

/// A Source as the host lists it: a Database of `server`. A spec without
/// `server` is a local Database: native-only, so the web host (`web`) is refused one.
#[derive(Deserialize)]
struct SourceSpec {
    id: String,
    server: Option<String>,
    display_name: Option<String>,
}

impl From<SourceSpec> for Source {
    fn from(spec: SourceSpec) -> Source {
        match spec.server {
            Some(server) => {
                let name = spec.display_name.unwrap_or_else(|| spec.id.clone());
                Source::server(spec.id, server, name)
            }
            None => Source::local(spec.id),
        }
    }
}

/// The search-window model behind a JSON boundary.
pub struct Model {
    window: SearchWindow,
}

impl Model {
    /// Builds the window from `sources_json` (an array of
    /// `{id, server?, display_name?}`) and `platform_json` (a `Platform`
    /// object; missing fields take their defaults).
    pub fn new(sources_json: &str, platform_json: &str) -> Result<Model, String> {
        let sources: Vec<SourceSpec> =
            serde_json::from_str(sources_json).map_err(|e| format!("sources: {e}"))?;
        let platform: Platform =
            serde_json::from_str(platform_json).map_err(|e| format!("platform: {e}"))?;
        if platform.web && sources.iter().any(|s| s.server.is_none()) {
            return Err(
                "sources: local Databases are native-only; the web has Server Databases".into(),
            );
        }
        Ok(Model {
            window: SearchWindow::new(sources.into_iter().map(Source::from).collect(), platform),
        })
    }

    /// Sends one `SearchWindowEvent` (JSON) and returns the
    /// `SearchWindowCommand`s it caused, as a JSON array.
    pub fn dispatch(&mut self, event_json: &str) -> Result<String, String> {
        let event: SearchWindowEvent =
            serde_json::from_str(event_json).map_err(|e| format!("event: {e}"))?;
        self.window.send(event);
        let commands: Vec<SearchWindowCommand> = self.window.drain_commands();
        serde_json::to_string(&commands).map_err(|e| format!("commands: {e}"))
    }

    /// The current `ViewState`, as JSON, with the texts a host would
    /// otherwise have to work out: each row's `display` (Size, Ext, Type and
    /// Flags cells, as native shows them), `elapsed_text`, and the
    /// Server's `thumbnail_bucket` for the Thumbnails size.
    ///
    /// `rows` holds only the rows around the scroll position the host last
    /// reported (`SearchWindow::view_window`): copying tens of thousands of
    /// rows on every event made the page stall. `rows_start` and `row_count`
    /// say where they are among all the rows.
    pub fn view(&self) -> Result<String, String> {
        let view = self.window.view_window();
        let mut value = serde_json::to_value(&view).map_err(|e| format!("view: {e}"))?;
        if let Some(rows) = value["rows"].as_array_mut() {
            for (json, row) in rows.iter_mut().zip(&view.rows) {
                json["display"] = row_display(&row.hit);
            }
        }
        if let Some(target) = &view.preview_target {
            value["preview_target"]["display"] = row_display(&target.hit);
        }
        // The selection line says the total in bytes; the page gets it worded.
        if let Some(size) = view
            .selection_status
            .as_ref()
            .and_then(|m| m.args.iter().find(|(name, _)| *name == "size"))
            .and_then(|(_, arg)| serde_json::to_value(arg).ok())
            .and_then(|v| v.as_u64())
        {
            value["selection_status"]["args"]["size_text"] = size_text(Some(size)).into();
        }
        value["elapsed_text"] = view
            .elapsed_ms
            .map_or(Value::Null, |ms| duration_ms_text(ms).into());
        value["thumbnail_bucket"] = view
            .thumbnail_size
            .map_or(Value::Null, |s| thumbnail_bucket_for(s).into());
        serde_json::to_string(&value).map_err(|e| format!("view: {e}"))
    }

    /// Whether the model acts on the key of this `KeyPressed` (or
    /// `KeyPressedOutsideQueryField`) event JSON now
    /// (see `SearchWindow::claims_key`): the host calls `preventDefault` for
    /// those and leaves every other key to the browser. Call it before
    /// `dispatch`.
    pub fn claims_key(&self, event_json: &str) -> Result<bool, String> {
        match serde_json::from_str(event_json).map_err(|e| format!("event: {e}"))? {
            SearchWindowEvent::KeyPressed { key, modifiers } => {
                Ok(self.window.claims_key(key, modifiers))
            }
            SearchWindowEvent::KeyPressedOutsideQueryField { key, modifiers } => {
                Ok(self.window.claims_key_outside_query_field(key, modifiers))
            }
            _ => Err("claims_key takes a KeyPressed or KeyPressedOutsideQueryField event".into()),
        }
    }
}

/// The settings model behind a JSON boundary: the same `SettingsWindow` the
/// native GUI drives, with the same events, commands and view state. The web
/// has no config file, so the model starts over an empty config document.
pub struct SettingsModel {
    window: SettingsWindow,
}

impl SettingsModel {
    /// Builds the model from `platform_json` (a settings `Platform` object;
    /// missing fields take their defaults). What the model asks of the host
    /// on start (`LoadPreferences`, `ListOwnTokens`, `LoadRemapRules`) is
    /// waiting in [`SettingsModel::drain_commands`].
    pub fn new(platform_json: &str) -> Result<SettingsModel, String> {
        let platform: SettingsPlatform =
            serde_json::from_str(platform_json).map_err(|e| format!("platform: {e}"))?;
        let window =
            SettingsWindow::new("", platform).map_err(|e| format!("settings model: {e}"))?;
        Ok(SettingsModel { window })
    }

    /// Sends one `SettingsWindowEvent` (JSON) and returns the
    /// `SettingsWindowCommand`s now waiting, as a JSON array.
    pub fn dispatch(&mut self, event_json: &str) -> Result<String, String> {
        let event: SettingsWindowEvent =
            serde_json::from_str(event_json).map_err(|e| format!("event: {e}"))?;
        self.window.send(event);
        self.drain_commands()
    }

    /// The commands waiting for the host (those `new` queued, until the
    /// first `dispatch`), as a JSON array.
    pub fn drain_commands(&mut self) -> Result<String, String> {
        let commands: Vec<SettingsWindowCommand> = self.window.drain_commands();
        serde_json::to_string(&commands).map_err(|e| format!("commands: {e}"))
    }

    /// The current `ViewState`, as JSON.
    pub fn view(&self) -> Result<String, String> {
        serde_json::to_string(&self.window.view()).map_err(|e| format!("view: {e}"))
    }
}

/// Whether a `SettingsWindowEvent` (JSON) is a commit a field makes by itself
/// when the keyboard leaves it, which the host keeps from the model while the
/// close question is up.
pub fn is_field_commit(event_json: &str) -> Result<bool, String> {
    let event: SettingsWindowEvent =
        serde_json::from_str(event_json).map_err(|e| format!("event: {e}"))?;
    Ok(event.is_field_commit())
}

/// The Error list model behind a JSON boundary: the same grouping, filter and
/// rows as the native Error list window.
pub struct ErrorList {
    model: locate64_core::ErrorListModel,
}

impl ErrorList {
    /// Reads the bytes of an Error list file, as the Server serves them.
    pub fn new(bytes: &[u8]) -> Result<ErrorList, String> {
        let list = read_error_list(bytes).map_err(|e| e.to_string())?;
        Ok(ErrorList {
            model: locate64_core::ErrorListModel::new(list),
        })
    }

    /// Sends one `ErrorListEvent` (JSON).
    pub fn dispatch(&mut self, event_json: &str) -> Result<(), String> {
        let event: ErrorListEvent =
            serde_json::from_str(event_json).map_err(|e| format!("event: {e}"))?;
        self.model.dispatch(event);
        Ok(())
    }

    /// How many rows the open groups and folders show.
    pub fn row_count(&self) -> usize {
        self.model.row_count()
    }

    /// How many errors the filter keeps.
    pub fn error_count(&self) -> usize {
        self.model.error_count()
    }

    /// The rows `[start, end)`, as a JSON array of `ErrorRow`s.
    pub fn rows(&self, start: usize, end: usize) -> Result<String, String> {
        serde_json::to_string(&self.model.rows(start, end)).map_err(|e| format!("rows: {e}"))
    }

    /// The row that row `at` is in; `None` for a group, or past the end.
    pub fn parent_row(&self, at: usize) -> Option<usize> {
        self.model.parent_row(at)
    }

    /// The errors the filter keeps as `path: message` lines.
    pub fn copy_all(&self) -> String {
        self.model.copy_all()
    }
}

fn row_display(hit: &Hit) -> Value {
    serde_json::json!({
        "size": size_text(hit.display_size()),
        "ext": hit.ext().unwrap_or_default(),
        "type": hit_type_text(hit),
        "flags": hit_flags_text(hit),
    })
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn performance_now() -> f64;
}

/// The model as JavaScript sees it. Every argument and result is a JSON
/// string; errors throw.
#[wasm_bindgen]
pub struct SearchWindowModel(Model);

#[wasm_bindgen]
impl SearchWindowModel {
    /// `new SearchWindowModel(sourcesJson, platformJson)`.
    #[wasm_bindgen(constructor)]
    pub fn new(sources_json: &str, platform_json: &str) -> Result<SearchWindowModel, JsError> {
        let model = Model::new(sources_json, platform_json).map_err(|e| JsError::new(&e))?;
        // slices of work (ordering many rows, say) last a few milliseconds each
        #[cfg(target_arch = "wasm32")]
        let model = {
            let mut model = model;
            model.window.set_clock(performance_now);
            model
        };
        Ok(SearchWindowModel(model))
    }

    /// Whether the last event's slice of work changed what the view shows: after a
    /// `WorkTick` that did not, the view is as it was.
    #[wasm_bindgen(js_name = workChangedView)]
    pub fn work_changed_view(&self) -> bool {
        self.0.window.work_changed_view()
    }

    /// Sends an event, returns the commands it caused (JSON array).
    pub fn dispatch(&mut self, event_json: &str) -> Result<String, JsError> {
        self.0.dispatch(event_json).map_err(|e| JsError::new(&e))
    }

    /// The view state (JSON object).
    pub fn view(&self) -> Result<String, JsError> {
        self.0.view().map_err(|e| JsError::new(&e))
    }

    /// Whether the model acts on this `KeyPressed` event's key now (the host
    /// then calls `preventDefault`). Ask before `dispatch`.
    pub fn claims_key(&self, event_json: &str) -> Result<bool, JsError> {
        self.0.claims_key(event_json).map_err(|e| JsError::new(&e))
    }
}

/// Following a Hit link: `query` is the address's query string, `access` is
/// `"signed_out"`, `"guest"` or `"user"`, `databases_json` the names of the
/// Databases the viewer sees. Returns `{"link": {"database", "published_path"} | null,
/// "route": "open" | "sign_in" | "gone"}`; an `open` link goes to the model as
/// `{"HitLinkFollowed": {"link": <link>}}`.
pub fn hit_link_route(query: &str, access: &str, databases_json: &str) -> Result<String, String> {
    let access: locate64_core::HitLinkAccess =
        serde_json::from_value(Value::String(access.to_string()))
            .map_err(|e| format!("access: {e}"))?;
    let databases: Vec<String> =
        serde_json::from_str(databases_json).map_err(|e| format!("databases: {e}"))?;
    let names: Vec<&str> = databases.iter().map(String::as_str).collect();
    serde_json::to_string(&locate64_core::HitLink::follow(query, access, &names))
        .map_err(|e| format!("route: {e}"))
}

/// `hit_link_route()` for JavaScript.
#[wasm_bindgen(js_name = hitLinkRoute)]
pub fn hit_link_route_js(
    query: &str,
    access: &str,
    databases_json: &str,
) -> Result<String, JsError> {
    hit_link_route(query, access, databases_json).map_err(|e| JsError::new(&e))
}

/// The Transforms a Database can have, as a JSON array of
/// `{"preset": "None" | "AccentFolding" | "Custom", "id": <Transform ID or null>}`
/// in the order the settings form offers them. A Custom Transform's ID is the
/// User's own, so its `id` is null.
pub fn transform_presets() -> Result<String, String> {
    let presets: Vec<Value> = TRANSFORM_CHOICES
        .iter()
        .map(|p| serde_json::json!({"preset": p, "id": p.id()}))
        .collect();
    serde_json::to_string(&presets).map_err(|e| format!("presets: {e}"))
}

#[wasm_bindgen(js_name = isFieldCommit)]
pub fn is_field_commit_js(event_json: &str) -> Result<bool, JsError> {
    is_field_commit(event_json).map_err(|e| JsError::new(&e))
}

/// `transform_presets()` for JavaScript.
#[wasm_bindgen(js_name = transformPresets)]
pub fn transform_presets_js() -> Result<String, JsError> {
    transform_presets().map_err(|e| JsError::new(&e))
}

/// The settings model as JavaScript sees it. Every argument and result is a
/// JSON string; errors throw.
#[wasm_bindgen]
pub struct SettingsWindowModel(SettingsModel);

#[wasm_bindgen]
impl SettingsWindowModel {
    /// `new SettingsWindowModel(platformJson)`.
    #[wasm_bindgen(constructor)]
    pub fn new(platform_json: &str) -> Result<SettingsWindowModel, JsError> {
        SettingsModel::new(platform_json)
            .map(SettingsWindowModel)
            .map_err(|e| JsError::new(&e))
    }

    /// Sends an event, returns the commands it caused (JSON array).
    pub fn dispatch(&mut self, event_json: &str) -> Result<String, JsError> {
        self.0.dispatch(event_json).map_err(|e| JsError::new(&e))
    }

    /// The commands the model queued when it was made (JSON array); call once
    /// right after the constructor.
    pub fn drain_commands(&mut self) -> Result<String, JsError> {
        self.0.drain_commands().map_err(|e| JsError::new(&e))
    }

    /// The view state (JSON object).
    pub fn view(&self) -> Result<String, JsError> {
        self.0.view().map_err(|e| JsError::new(&e))
    }
}

/// The Error list model as JavaScript sees it; `free()` releases the list.
#[wasm_bindgen]
pub struct ErrorListModel(ErrorList);

#[wasm_bindgen]
impl ErrorListModel {
    /// `new ErrorListModel(bytes)`: the bytes of an Error list file.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<ErrorListModel, JsError> {
        ErrorList::new(bytes)
            .map(ErrorListModel)
            .map_err(|e| JsError::new(&e))
    }

    /// Sends an `ErrorListEvent` (JSON).
    pub fn dispatch(&mut self, event_json: &str) -> Result<(), JsError> {
        self.0.dispatch(event_json).map_err(|e| JsError::new(&e))
    }

    /// The visible rows.
    pub fn row_count(&self) -> usize {
        self.0.row_count()
    }

    /// The errors the filter keeps.
    pub fn error_count(&self) -> usize {
        self.0.error_count()
    }

    /// The rows `[start, end)` (JSON array).
    pub fn rows(&self, start: usize, end: usize) -> Result<String, JsError> {
        self.0.rows(start, end).map_err(|e| JsError::new(&e))
    }

    /// The row that row `at` is in; `undefined` for a group.
    pub fn parent_row(&self, at: usize) -> Option<usize> {
        self.0.parent_row(at)
    }

    /// The text of "Copy all".
    pub fn copy_all(&self) -> String {
        self.0.copy_all()
    }
}
