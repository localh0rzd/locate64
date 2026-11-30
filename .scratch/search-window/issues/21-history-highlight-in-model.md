# 21: History highlight and Tab completion move into the model (GUI and web share it)

**What to build:** The History dropdown's highlight (↑/↓ walking the entries, Enter choosing the highlighted one) and Tab taking the first autocomplete suggestion live outside the model today: the GUI keeps them in `locate64-gui/src/input.rs` (`Keyboard::route`) and the web host repeats them in `web/src/lib/host.ts` (`Host.pressKey`). Move them into the search-window model, so a key press is one `KeyPressed` event for both clients and the highlight is part of `ViewState` (and `claims_key` covers Tab and the History arrows).

**Blocked by:** none

**Status:** needs-triage

- [ ] `ViewState` carries the highlighted History entry; ↑/↓ move it, Enter chooses it, Esc closes History
- [ ] Tab in the Query field accepts the first suggestion; the model claims the key only when there is one
- [ ] A printable key the model leaves alone while the Query has focus (the page's focus was elsewhere) is typed into the Query: the web host's "unclaimed printable key focuses the Query" fallback in `Search.svelte` moves into the model's key handling
- [ ] `locate64-gui` and `web/` drop their own copies; the model's tests cover it

## Comments

- Filed from the second review round of search-window/17 pass B (2026-11-30). `web/src/lib/host.ts` has a TODO pointing here.
