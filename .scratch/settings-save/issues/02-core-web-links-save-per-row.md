# 02: Core: Web links save each row when it is committed

**What to build:**
- In `crates/locate64-core/src/settings_window/web_links.rs`, drop the draft-and-Save model:
  - a committed row edit (`FieldCommitted`, Return or focus leaving) sends the list to the Server as today (`PUT /api/v1/admin/web-links` or `/web-links/own`);
  - a row that is not valid shows its error under the field and is not sent, and the valid rows are still sent;
  - a new row that has something typed in it but is not committed yet is **pending** (01).
- Removing a row asks first, with a red **Remove web link** (spec "Buttons").
- `WebLinksSaveRequested`, `can_save` and the list-level dirty state go.
- `discard_admin_edits` and the folder wizard's "Web links has unsaved edits" refusal (`wizard.rs`) go, or shrink to what is still needed.
- A refusal from the Server shows under the row it concerns and keeps the typed text (pending again).

See spec "Saving".

**Blocked by:** 01

**Status:** done

- [x] Core tests:
  - committing a valid row sends once;
  - an invalid row is not sent, and the others are;
  - a refusal keeps the text and marks the row;
  - removing asks, and only the confirmed removal is sent;
  - the wizard finishes a web link while another row is being typed.
- [x] A new row with content is pending and is sent by the footer's Save (01)
- [x] wasm rebuilt (see the memory note on wasm-bindgen)

## Comments

- 2026-12-25, orchestrator: landed after two review rounds.
  - Each row has an `id`; events, the removal question and both UIs use it, not the index. One store is on its way per list, the newest list queued behind it, and only committed rows are sent.
  - The last store wins: the API has no version. A change someone else made to another row survives; one to the same link is overwritten.
  - A second × during "Saving, then closing…" waits for a queued list on the desktop, but not for the answer to the store on its way: if the Server then fails it, nobody is told.
  - New random test with a fake Server: `tests/settings_window_web_links_model.rs`.
  - Possible later: the matching of rows in `load` has four rules. If the lists of failed stores were kept instead, one merge would do.
