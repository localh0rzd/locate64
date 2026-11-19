# 01: Settings model walking skeleton (load → edit → validate → Apply)

**What to build:** The settings model in `locate64-core` (see `../spec.md`), exposed through `locate64-wasm`: constructed from a config document and platform inputs, it accepts "field edited", Apply and Cancel, validates with the core Config module, and emits a "write config" command carrying a format-preserving TOML document (`toml_edit`). Start with renaming a Database. This sets the test pattern: fixture config + inputs → model → events → view state and commands; written config re-parsed.

**Blocked by:** None; external prerequisite: `.scratch/local-index-core/issues/05` (Config module)

**Status:** done

- [x] Renaming a Database and Applying writes a document that keeps comments, key order and unknown keys
- [x] A duplicate name shows a field-level Fluent-coded error and Apply is disabled
- [x] Cancel restores the last applied values and emits no write
- [x] Validation results match what the core Config module reports for the same document

## Comments

- Done: the model lives in `locate64-core::settings_window` only; no `locate64-wasm` crate exists yet, so "exposed through locate64-wasm" stays open for the web tickets (12/17). Core `Config` now accepts unknown top-level keys (kept strict inside Databases and Roots). Rows are keyed by `DatabaseRowId`. No `.ftl` entries yet for the `settings-error-*` ids.
