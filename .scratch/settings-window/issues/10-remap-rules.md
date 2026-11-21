# 10: Remap rules section

**What to build:** Ordered list of Remap rules per Server (prefix → target), add/edit/delete, reorder by drag or keyboard with "first match wins" stated; "test a path" using the same remap function as the search-window model; Windows separator conversion for `\\host\share` and `X:\` targets; import suggested rules with per-rule choice; native warns when a target doesn't exist (existence-check command); storage is TOML natively and a web-storage command on the web (stories 39–45).

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/05` (suggested Remap rules)

**Status:** done

- [x] Reordering changes which rule "test a path" reports
- [x] Separator conversion matches the search-window model's output
- [x] Import lets the user pick a subset
- [x] Web input routes storage through the web-storage command, not config

## Comments

- Model in `crates/locate64-core/src/settings_window/remap.rs`, tests in `tests/settings_window_remap.rs`. Native rules are stored as `[[servers."<url>".remap]]` (`from`, `to`) and act at once, not on Apply (like Server changes; unapplied Database edits are not written along). Web: `Platform.remap_in_web_storage`, `StoreRemapRules` / `RemapRulesLoaded`; no existence checks there.
- "Test a path" calls `remap_path`; the matching rule is found by re-running it on rule prefixes, so there is no second matching implementation. Targets that look like Windows paths are stored with backslashes (`X:/x` becomes `X:\x`); the conversion is done by `RemapRule::new`, so a hand-written `X:/media` in the config also remaps to `X:\media\...` in both models.
- Decided (user, 2026-11-21): Remap edits keep acting at once like Server changes; Cancel does not undo them.
- Validation lives in core `config.rs` (`RemapRuleText::checked`, `ConfigError::InvalidRemap`, `ServerDef.remap`); a malformed hand-written rule shows as `RemapServerView.config_error` with the same message id as a typed one. Suggestion failures are an enum (`NotSignedIn | Unreachable | Status`); the model dedupes suggestions first-per-prefix, so when two Databases suggest the same prefix only the first is offered. Existence checks are re-asked after any rule change and on config reload. Web: the model emits `LoadRemapRules { server }` per `Platform.remap_servers`.
- Deferred: no event feeds edited rules to the search-window model (`RemapRulesChanged`) and the search-window host does not read `ServerDef.remap` yet (noted in settings-window/16); the Slint and Svelte rendering; Fluent text; web host (localStorage) code, which waits for the wasm/web crates; per-Database suggestions are merged per Server, not shown per Database; suggested rules whose target is malformed are dropped silently on import; no duplicate-prefix warning (first match wins, a later duplicate is simply shadowed).
- The model was written before its tests in one pass (not a strict red-green loop); the tests were then added at the same seam.
