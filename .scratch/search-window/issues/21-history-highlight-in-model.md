# 21: History highlight and Tab completion move into the model (GUI and web share it)

**What to build:** The History dropdown's highlight (↑/↓ walking the entries, Enter choosing the highlighted one) and Tab taking the first autocomplete suggestion live outside the model today: the GUI keeps them in `locate64-gui/src/input.rs` (`Keyboard::route`) and the web host repeats them in `web/src/lib/host.ts` (`Host.pressKey`). Move them into the search-window model, so a key press is one `KeyPressed` event for both clients and the highlight is part of `ViewState` (and `claims_key` covers Tab and the History arrows).

**Blocked by:** none

**Status:** done

- [x] `ViewState` carries the highlighted History entry; ↑/↓ move it, Enter chooses it, Esc closes History
- [x] Tab in the Query field accepts the first suggestion; the model claims the key only when there is one
- [x] A printable key the model leaves alone while the Query has focus (the page's focus was elsewhere) is typed into the Query: the web host's "unclaimed printable key focuses the Query" fallback in `Search.svelte` moves into the model's key handling
- [x] `locate64-gui` and `web/` drop their own copies; the model's tests cover it

## Comments

- Filed from the second review round of search-window/17 pass B (2026-11-30). `web/src/lib/host.ts` has a TODO pointing here.
- 2026-12-04, orchestrator: done.
  - **Model:** `key_action(key, modifiers, in_field)` is the one place that decides what a key does; `press_key` carries it out and `claims_key` reports it. `ViewState::history_highlight` holds the highlighted History entry. The new `KeyPressedOutsideQueryField` event types a printable key into the Query when the host's text field did not get it.
  - **GUI:** `Keyboard::route` sends every key to the model and sets `accept` from `claims_key`.
  - **Web:** `host.ts`, `keys.ts` and `Search.svelte` use the new events, with tests in `host.test.ts` and `render.test.ts`.
  - **Tests:** core, wasm and gui tests pass on Windows; clippy and fmt are clean.
  - **Checked by hand in the Windows GUI:**
    - ↑/↓ walk History and Enter runs the highlighted entry; Esc closes History.
    - Tab accepts `ext:` from "ex"; with no suggestion, Tab moves the focus.
    - A key typed outside the field goes to the Query.
    - Shift+Down leaves the focus in the Query.
    - Esc closes the filter editor and the context menu.
    - The GUI's popup menus are mouse-only, as before.
  - **Not run here:** there is no Node or wasm toolchain on this VM, so the web tests, the typecheck and the wasm rebuild still need to run elsewhere.
