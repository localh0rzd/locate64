# 25: Desktop Settings shows a Server Database's past Update history

**What to build:** The desktop Settings window's Server Databases section gets a per-Database "Update history" panel that sends `ServerUpdateHistoryRequested { server, database }` when opened and renders what the model returns, including errors, with an empty-state line (story 62). Today the GUI never sends that event, so the model only knows Updates it saw finish while the window was open; a failed scan from last night is invisible.

**Blocked by:** none (the model event already exists; settings-window/17 pass B does the same on the web)

**Status:** done

- [x] Each Server Database has an Update history panel that loads past Updates when opened
- [x] Failed Updates show their error; no history shows an empty-state line

## Comments

- 2026-11-30, from the settings-window/17 pass B review. Not part of the MVP (desktop GUI).

- 2026-12-04, orchestrator: done. Each Server Database in the Slint Settings window gets a History line ("▸/▾ Update history (N Updates)"); opening sends `ServerUpdateHistoryRequested`, closing sends nothing. Until the answer arrives the panel reads "Loading…"; then newest-first entries (date, scheduled/by hand, entries and seconds or the failure text in the error colour, excluded count, first path errors, "… and N more") or "No Updates recorded". Open panels are pruned to the Databases in view, so a re-created Database comes back closed. Logic and tests in `settings_admin_rows.rs` / `tests/settings_admin_rows.rs`; texts in `format.rs` (`TODO(fluent)`). Not checked by eye in the running window (compiled and covered headless only).
