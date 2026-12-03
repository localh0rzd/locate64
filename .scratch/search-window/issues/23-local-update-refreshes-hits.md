# 23: A finished Local Update refreshes the Hits on screen

**What to build:** When an Update of a local Database finishes, the search window searches that Database again, as it already does for a Server Database. Today the Hits on screen stay those of the old Index until the Query changes or the GUI restarts. Seen on 2026-12-03 in the running GUI (search-window/22, last comment): after Local "Update now" and "Update all", `Home.l64` held the new files but the results did not list them; they appeared after a restart. A Server Database's new file appeared by itself.

Cause, read in the code but not proven by a test: the GUI sends `SearchWindowEvent::IndexUpdated` only for `Announcement::IndexUpdated { server, database }`, which comes from a Server's event stream (`crates/locate64-gui/src/update_host.rs`). A local Update ends as `NewsKind::Finished`, which becomes `UpdateFinished`, and the model does not refresh the Source on that. The model's `IndexUpdated` handling (`crates/locate64-core/src/search_window.rs`) already forgets the Hits held for narrowing and refreshes the Source.

**Blocked by:** none

**Status:** done

## Acceptance criteria

- [x] The cause is confirmed by a test that fails before the fix.
- [x] A local Update that succeeds refreshes that Database's Hits without the user doing anything, whether it was started from the sidebar ("Update now", "Update all") or from Settings. It also does so for one started outside the GUI (CLI, systemd timer), if the GUI learns of its end.
- [x] A failed or cancelled Update, which leaves the old Index in place, does not search again.
- [x] The refresh reads the new Index, not one the searcher still holds open, and later narrowing does not use the old Hits.
- [x] Other Sources' Hits stay, and an unchecked Source stays without Hits.
- [x] Server Databases behave as before: one refresh per new Index version, not two.
- [x] Nothing is decided in Slint (ADR-0002).
- [x] Checked by hand in the running GUI (orchestrator): a new file appears after Local "Update now".

## Comments

**Implementer (2026-12-03):** Cause confirmed: the model refreshed a Source only on `IndexUpdated` (Server only), so a local `UpdateFinished` (Succeeded) searched nothing; a second cause was that `LocalSearcher` kept the `Databases` it opened at start, so even a refresh would have read the old Index. Fix: `SearchWindow` on `UpdateFinished { Succeeded }` of a local Source forgets the narrowing Hits and refreshes that Source (Server Sources excluded, their `IndexUpdated` stays the one refresh); `LocalSearcher::reopen` swaps in a fresh Index; the GUI's update sink calls it via `Announcement::replaced_local_index` before the events reach the model (also covers CLI/timer Updates the host sees end). Tests: core `search_window.rs` and `search_window_narrow.rs`, gui `host.rs` and `update_host.rs`. Not covered by a test: the wiring call in `main.rs` (needs the running GUI, the hand check). The web wasm needs no rebuild for behaviour (no local Sources there); wasm crate builds under clippy.

**Implementer, review fixes:** A reopen that cannot read the Index keeps the old one (logged). An outside Update that was asked to stop but left a newer Index is announced Succeeded, not Cancelled. Limitation: an outside Update (CLI, timer) that starts and ends between two polls of the progress directory (5 s idle, 1 s busy) is never announced, so its Hits stay old until the next announced Update or a GUI restart.

