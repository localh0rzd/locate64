# 03: Show that a search is running

**What to build:** The search window's `ViewState` gains `searching: bool`: true from the keystroke or chip change (debounce included) until every checked Source has answered, false in the Start panel and once the search is cancelled or fails. Streaming mode stays `searching` until its last Hit. When `searching` has been true for ~150 ms, the web UI and the desktop GUI dim the Hits on screen (reduced opacity) and show a small spinner in the status bar; both go away when it turns false. Fast searches show nothing. See spec, Busy feedback.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Core tests: typing sets it; the last Source answering clears it; with two Sources it stays until both answer; an error or cancel clears it
- [ ] Web: dimming and spinner after the delay, none for a fast search; the spinner has an accessible status label
- [ ] Desktop GUI: the same, hand-checked
- [ ] wasm rebuilt after the model change
