# 01: Settings model walking skeleton (load → edit → validate → Apply)

**What to build:** The settings model in `locate64-core` (see `../spec.md`), exposed through `locate64-wasm`: constructed from a config document and platform inputs, it accepts "field edited", Apply and Cancel, validates with the core Config module, and emits a "write config" command carrying a format-preserving TOML document (`toml_edit`). Start with renaming a Database. This sets the test pattern: fixture config + inputs → model → events → view state and commands; written config re-parsed.

**Blocked by:** None; external prerequisite: `.scratch/local-index-core/issues/05` (Config module)

**Status:** ready-for-agent

- [ ] Renaming a Database and Applying writes a document that keeps comments, key order and unknown keys
- [ ] A duplicate name shows a field-level Fluent-coded error and Apply is disabled
- [ ] Cancel restores the last applied values and emits no write
- [ ] Validation results match what the core Config module reports for the same document
