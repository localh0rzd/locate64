# 13: One rule in one place: cleanup after the final review

**What to build:** Findings of the final standards review of settings-save and update-error-list that only show across tickets. No new behaviour, except where the two apps differ today.

Logic that belongs in the core (ADR-0001, ADR-0002):

- Which commits are held back while the close question is up: today `COMMITS` in `Settings.svelte` (queues) and `held_back` in `settings_footer.rs` (drops). One rule in `closing.rs`, so that a new field is listed once.
- Error list: parent row lookup, the split of a path label, and the one-line form of a path (newlines) are written per app and differ (`\` is a separator in the desktop only for Windows paths, on the web always). Move them to `ErrorListModel`; `PathError::fmt` uses the same one-line form.

Stale or misplaced comments and documents:

- `save_marks.rs` (~43) names a `saved-seq` that does not exist; the title of `locate64-wasm/src/lib.rs`; ADR-0019's list of inline forms (suggested Remap rules, and the web's user forms from 12); comments above the wrong function in `settings_app.rs` (`web_link_row_act`) and `WebLinks.svelte` (`entered`).

Smaller:

- German texts of the close question: the same words as elsewhere ("Globale Ausschlüsse", "Pfadregel", "Zugriffsregel", "Datenbank").
- `load_error_list` and `Client::error_list` have only test callers: the desktop uses the client's method instead of building the URL itself, or they go.
- One Tab trap and one `downOnBackdrop` helper for the web's dialogs.
- One struct for (Server, Database) in the desktop's Error list, instead of three spellings.
- `settle_form`/`form_report` and `settle_forms`/`form_reports` do the same job: one name.
- Tests that sleep a fixed time (`idle()` in `settings_app.rs`, 300 ms in `settings-marks.test.ts`): wait for the condition (docs/agents/test-seams.md).

**Blocked by:** none

**Status:** done

- [x] Core tests for the moved rules; both apps use them, and no second copy is left
- [x] All suites pass

## Comments

- A long label with right-to-left characters is not cut in two, so both apps elide it at its end, not in the middle as `update-error-list` says (two boxes would put the pieces in the wrong order). The tooltip has the full path.
- The core says which commits are held back while the close question is up. What happens to them differs on purpose: the desktop drops them, because what is typed stays in the model and the field commits it again when the keyboard next leaves it; the web queues them and sends them when the field is left, because a browser raises no new `change` for a text that did not change.
- A label is cut 20 characters before its end when its last name is longer. That counts characters, so it may split a grapheme cluster, as the cuts in both apps did before.
