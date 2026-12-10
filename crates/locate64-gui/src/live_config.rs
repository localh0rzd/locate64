//! What the open search window takes from the config file without a
//! restart (native-ui-overhaul/14): the Servers' Remap rules, the language
//! and the thumbnail settings. Made in Settings or by hand, the new text goes
//! through [`LiveConfig::changed`], which says what to send and what to apply.

use locate64_core::search_window::{Language, RemapRule, SearchWindowEvent};
use locate64_core::settings_window::{
    ThumbnailSettings, language_from_text, thumbnail_settings_from_text,
};
use locate64_core::{Config, normal_url};
use std::collections::BTreeMap;

/// What the last config text said about the live state.
pub struct LiveConfig {
    /// Each Server's rules by normalised URL.
    remap: BTreeMap<String, Vec<RemapRule>>,
    language: Language,
    thumbnails: ThumbnailSettings,
}

/// What a new config text changes.
#[derive(Debug, Default)]
pub struct Changes {
    /// For the search window.
    pub events: Vec<SearchWindowEvent>,
    /// The new thumbnail settings, for the thumbnail Executor.
    pub thumbnails: Option<ThumbnailSettings>,
}

fn remap_of(text: &str) -> Option<BTreeMap<String, Vec<RemapRule>>> {
    let (defs, _) = Config::parse_servers_lenient(text).ok()?;
    Some(
        defs.iter()
            .map(|d| {
                (
                    normal_url(&d.url),
                    d.remap.iter().map(|r| r.to_rule()).collect(),
                )
            })
            .collect(),
    )
}

impl LiveConfig {
    /// Starts from the config `text` read at startup. The events are the
    /// Remap rules of every Server (the window starts without any).
    pub fn start(text: &str, os_language: Option<&str>) -> (LiveConfig, Vec<SearchWindowEvent>) {
        let remap = remap_of(text).unwrap_or_default();
        let events = remap
            .iter()
            .map(|(server, rules)| SearchWindowEvent::RemapRulesChanged {
                server: server.clone(),
                rules: rules.clone(),
            })
            .collect();
        let live = LiveConfig {
            remap,
            language: language_from_text(text, os_language),
            thumbnails: thumbnail_settings_from_text(text),
        };
        (live, events)
    }

    /// The language in use now.
    pub fn language(&self) -> Language {
        self.language
    }

    /// The thumbnail settings in use now.
    pub fn thumbnails(&self) -> &ThumbnailSettings {
        &self.thumbnails
    }

    /// The config is now `text`: what differs from before. Text that does not
    /// parse (a half-made edit) changes nothing.
    pub fn changed(&mut self, text: &str, os_language: Option<&str>) -> Changes {
        let mut changes = Changes::default();
        if let Some(now) = remap_of(text) {
            // a Server gone from the config loses its rules
            for server in self.remap.keys().filter(|s| !now.contains_key(*s)) {
                changes.events.push(SearchWindowEvent::RemapRulesChanged {
                    server: server.clone(),
                    rules: Vec::new(),
                });
            }
            for (server, rules) in &now {
                if self.remap.get(server) != Some(rules) {
                    changes.events.push(SearchWindowEvent::RemapRulesChanged {
                        server: server.clone(),
                        rules: rules.clone(),
                    });
                }
            }
            self.remap = now;
        } else {
            return changes;
        }
        let language = language_from_text(text, os_language);
        if language != self.language {
            self.language = language;
            changes
                .events
                .push(SearchWindowEvent::LanguageChanged(language));
        }
        let thumbnails = thumbnail_settings_from_text(text);
        if thumbnails != self.thumbnails {
            self.thumbnails = thumbnails.clone();
            changes.thumbnails = Some(thumbnails);
        }
        changes
    }
}
