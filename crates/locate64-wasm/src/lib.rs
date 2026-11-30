//! The search-window model for the browser.
//!
//! All behaviour lives in `locate64_core::search_window`. This crate only
//! turns JSON into the model's inputs and its outputs back into JSON, so the
//! Svelte app and the native GUI drive the same model with the same events
//! and read the same view state. Time and the searcher's zone enter as
//! values the host passes in (`Platform.time_zone`, timer events).
//!
//! The logic is [`Model`], plain Rust that tests call natively;
//! [`SearchWindowModel`] is the `wasm-bindgen` wrapper around it.

use locate64_core::search_window::{
    Platform, SearchWindow, SearchWindowCommand, SearchWindowEvent, Source,
};
use serde::Deserialize;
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

    /// The current `ViewState`, as JSON.
    pub fn view(&self) -> Result<String, String> {
        serde_json::to_string(&self.window.view()).map_err(|e| format!("view: {e}"))
    }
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
        Model::new(sources_json, platform_json)
            .map(SearchWindowModel)
            .map_err(|e| JsError::new(&e))
    }

    /// Sends an event, returns the commands it caused (JSON array).
    pub fn dispatch(&mut self, event_json: &str) -> Result<String, JsError> {
        self.0.dispatch(event_json).map_err(|e| JsError::new(&e))
    }

    /// The view state (JSON object).
    pub fn view(&self) -> Result<String, JsError> {
        self.0.view().map_err(|e| JsError::new(&e))
    }
}
