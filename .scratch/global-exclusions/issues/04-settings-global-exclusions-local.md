# 04: Settings window: Global exclusions block for local Databases

**What to build:** In the shared Settings window model and the Slint GUI, add a "Global exclusions" block at the top of the Databases page with:
- the pattern list, with remove buttons;
- an add field, validated with the core compile function from 01 (inline error, nothing saved when invalid);
- "Add common development folders";
- the hint "Applies at the next Update";
- "Update all now".

Each Root row gets a "Use global exclusions" switch (`global_exclude`). Edits go through `toml_edit`, preserving the file's formatting.

The preset is `node_modules/`, `.git/`, `.hg/`, `.svn/`, `__pycache__/`, `.venv/`, `.tox/`, `.mypy_cache/`, `.pytest_cache/`, `.gradle/`, `.next/`, `.nuxt/`, `.terraform/`. The button appends, in this order, only the entries that aren't already present (exact text), and leaves existing ones in place.

**Blocked by:** 02

**Status:** done

- [x] Adding a valid pattern writes it to the top-level `exclude`; an invalid one shows the error and writes nothing
- [x] Removing a pattern, including a preset one, writes the change
- [x] Pressing the preset button twice gives the same list as pressing it once; existing entries keep their order
- [x] The Root switch writes `global_exclude = false` / removes it
- [x] "Update all now" emits an Update for every local Database
- [x] Model tested in the `tests/settings_window_databases.rs` style; GUI wiring checked by eye

## Comments

- Done 2026-11-26. Checked by eye on Xwayland: add/remove, invalid-pattern error under the field (field keeps its text), preset idempotent, per-Root switch writes/removes `global_exclude = false`, config comments and quote style preserved. "Update all now" stays a no-op until update-control/05 wires StartUpdate.
