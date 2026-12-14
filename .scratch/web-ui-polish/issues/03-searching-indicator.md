# 03: Show that a search is running

**What to build:** The search window's `ViewState` gains `searching: bool`: true from the keystroke or chip change (debounce included) until every checked Source has answered, false in the Start panel and once the search is cancelled or fails. Streaming mode stays `searching` until its last Hit. When `searching` has been true for ~150 ms, the web UI and the desktop GUI dim the Hits on screen (reduced opacity) and show a small spinner in the status bar; both go away when it turns false. Fast searches show nothing. See spec, Busy feedback.

**Blocked by:** none

**Status:** done

- [x] Core tests: typing sets it; the last Source answering clears it; with two Sources it stays until both answer; an error or cancel clears it
- [x] Web: dimming and spinner after the delay, none for a fast search; the spinner has an accessible status label
- [x] Desktop GUI: the same, hand-checked
- [x] wasm rebuilt after the model change

- 2026-12-10, orchestrator: built. Core `ViewState.searching` (`SearchWindow::searching()` next to `pending()`): false in the Start panel; true from the keystroke (debounce included) until every checked Source has answered, through a stream to its trailer; a failure or cancel clears it. Web: a 150 ms timer on `$derived(view.searching)` (so new views don't restart it) dims `.main.busy .results` and shows an `aria-hidden` spinner with sr-only "Searching…" in the status bar. GUI: `searching` in `main.slint` with a 150 ms `Timer`, both Hit views at 0.5 opacity, a Path spinner in the status bar; headless tests in `tests/popups.rs` (`busy`). wasm rebuilt. Desktop GUI hand check still to do.

## Comments

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: desktop hand check passed: with a slow Server search over 1,002,001 files the Hits are dimmed and the status bar shows the spinner with "Searching… 1000 Hits so far" and Cancel; a fast search shows nothing. (That the count then stops moving is another fault, native-ui-overhaul/19.) Done.
