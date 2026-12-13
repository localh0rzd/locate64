# 14: Language, thumbnail settings and Remap rules apply live

**What to build:** The desktop search window follows Settings changes to the language (remove the TODO in `settings.rs`; same callback path as `HistoryLimitChanged`), thumbnail settings, and Remap rules. Remap rules are a bug today: the desktop GUI never sends `SearchWindowEvent::RemapRulesChanged`; send it at startup and on every change (Settings or config file). See spec, Live state.

**Blocked by:** none

**Status:** needs-info

- [x] GUI tests: a Remap rule applies to Server Hits at startup and after a change; a language change re-renders the search window; a thumbnail setting change takes effect on the next thumbnail
- [ ] Hand check of the language switch

## Comments

- The language hand check is moot until the Fluent catalogs exist: the Slint texts are English only, so a switch shows nothing. The model follows (`SearchWindowEvent::LanguageChanged`, tested); `TODO(fluent)` in `main.rs` `config_file_changed` marks where the Slint texts get re-localised.
- Thumbnail settings: the diff (`LiveConfig::changed`) is tested; the hand-over to the shared `MediaExecutor::set_settings` in `config_file_changed` has no cheap seam and is untested here (`set_settings` itself has a unit test in `thumbnails.rs`).
- The one-second config poller now lives in `main.rs` (theme, Remap rules, language, thumbnails); the unloaded-config window (`show_unloaded`) no longer follows theme edits by hand.
- Close-out (orchestrator): landed after one review round. Language hand check pending (moot until Fluent catalogs exist).

- 2026-12-13, status check: the code has landed. The last box cannot be checked while the desktop texts are English only, and no ticket covers the Fluent catalogs. To decide: file a catalog ticket that takes over this check and close this one, or keep this open until the catalogs exist.
