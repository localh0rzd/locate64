# 22: Popup menu items forward their event

**What to build:** Clicking an item in a popup of the native search window does what it says. Today several items close the popup and nothing else happens. Seen on 2026-12-03 in the running GUI (search-window/18, last comment):

- Failing: ☆ "Save to This computer" (nothing saved, no message), the column "+" → Created, "+ filter" → created, context menu → Copy path (clipboard unchanged).
- Working: View menu → List, the Action bar's Copy path, Ctrl+S in the ☆ popup's place.

The failing items in `crates/locate64-gui/ui/main.slint` are created in a `for` and call `popup.close()` before they forward the event. The working View menu items are not in a `for`. Likely cause, **not proven**: closing destroys the repeated item, so the rest of its handler is skipped. Confirm the cause (a failing test, or Slint 1.19's source in the cargo registry) before fixing it.

**Blocked by:** none

**Status:** done

## Acceptance criteria

- [x] The cause is confirmed and written in a comment below.
- [x] These popups forward their event and then are closed: ☆ save targets, "+ filter", column "+", context menu, user menu, Update all, Update start and stop. The ☆ popup still clears its name field, and the typed name still reaches the event.
- [x] Handlers that run while the popup is still open are safe: an event that replaces the model the items come from, opens another popup or window, or itself calls `close-context` does not panic or leave the popup up.
- [x] Every other `close()`-then-forward handler in `crates/locate64-gui/ui/*.slint` is checked, and fixed if it has the same fault.
- [x] The same model events are forwarded as before; nothing is decided in Slint (ADR-0002) and core is untouched.
- [x] A headless test fails before the fix and passes after it, if the existing test setup or Slint's testing backend at the pinned version allows it without a heavy new dependency. If not, the comment says why.
- [x] Checked by hand in the running GUI (orchestrator).

## Comments

### Implementer, 2026-12-03

**Cause (confirmed).** The popup's content is its own item tree, owned by the window's active popups. `popup.close()` removes and drops it (`WindowInner::close_popup`, i-slint-core 1.19.0 window.rs). The items made by a `for` are repeated components that reach `root` through a Weak parent chain item -> popup component -> window; once the popup is dropped that chain no longer upgrades, so the rest of the handler (`root.<event>(...)`) is skipped. Items that are not repeated run with a strong reference to their own component for the whole handler, which is why View menu items worked. Evidence: the headless tests below failed with the old order and pass with the new one.

**Fix.** In `ui/main.slint`, each handler forwards its event first and closes last. This fixes the items that are in a `for` inside their popup: the ☆ save targets (name sent, field cleared, then close), "+ filter", the user menu, column "+" and the context menu. Update all, Update now and Stop are not in a `for` inside their popup, so by the cause above they never had the fault; their reorder is for consistency only. The close policy does not matter (it only decides which outside clicks close a popup). The non-repeated `MenuTitle` items (View, Search, Tools) keep close-then-forward. A comment at `component MenuItem` states the rule. No other `.slint` file closes a popup.

**Tests.** `crates/locate64-gui/tests/popups.rs` runs the real `MainWindow` on Slint's software renderer with a tiny `Platform` (no new dependency), clicking through `dispatch_event`; buttons are found by clicking a coarse grid. Each test below failed with the old order for its own popup (the popup's lines reverted alone) and passes now:
- Context menu: forwards the index and closes; an event that replaces the model; one that calls `close-context`; one that opens another menu (the new menu stays up; the old one is gone).
- Save popup: the typed name and target index reach the event and the popup closes; a reopened popup starts with an empty name.
- "+ filter" forwards the name; the user menu forwards (line, item); column "+" forwards the index.

Not covered: the `name-input.text = ""` line itself (every `show()` builds a new popup, so a reopened popup is empty regardless); `ctx.close()` itself in the context menu (its default close-on-click policy closes that popup anyway); Update all, Update now and Stop (no fault by the cause, not tested).

**Second cause: renders replace the models (found by hand).** `present::render` set a new `ModelRc` for each list on every render. Slint then recreates every repeated item. A popup declared in a `for line in root.sidebar` row (user menu, Update all, Update now/Stop) died with its row on any render while it was open (Query blur from opening it, stream, health or Update progress events): the popup vanished, or "Update all" closed it and the click fell through to the Source row. For lists whose popups are not in a row (save targets, "+ filter", column "+", context menu) the popup stayed, but a render between press and release recreated the items and the click was lost.

**Fix.** `rows::sync_model` / `sync_model_keeping` (lib, `src/rows.rs`) update the window's current `VecModel` in place with `sync_rows`; `present.rs` uses them for the sidebar (and the start panel's sources), save targets, filter menu, addable columns, and the actions and context actions. `menu_labels` is a nested model compared by identity, so `same_strings` keeps the old one when the labels are equal (without it the user menu's items are recreated between press and release; checked). `main.rs` is untouched.

**Tests.** `tests/popups.rs`, `across_renders`: each popup (user menu, Update all, Update now, "+ filter", column "+", save targets, context menu) is opened, then a render comes before the click, and between press and release, with unchanged lists and with changed line text (Update progress). Before the fix (new model per render) all 7 failed (the sidebar popups already at "render before the click", the others between press and release); they pass now. The test mimics `present::render` with the same lib helpers, since `present` is a module of the binary and not reachable from tests. Headers and saved-lines hold no popup (column "+" is beside the header `for`); the tests replace them with new models on every render and the popups still work, so they were left as they are.

**Review follow-up.** Updating lists in place broke two things that relied on a new model, both fixed in `main.slint` with tests in `popups.rs` (`hints`; each failed before): (1) `changed actions` no longer fired, so the Action bar's stale hint stayed (search-window/18): it now tracks `actions.length` (`action-count`); (2) `PushButton` and `MenuItem` set their hint only on `has-hover`, so a tooltip that changes under a resting pointer went stale: each now has `changed tooltip`. `rows::sync_model`, `sync_model_keeping` and `same_strings` have direct tests in `tests/rows.rs`. A popup acts by its line index, safe because a window's Sources are fixed for its life (noted at `sidebar_data`).

### Orchestrator, 2026-12-03

Checked by hand in the running GUI (X11, light theme). On the final build: Local Update now and Update all (both with the Query focused first), column "+" → Created, "+ filter" → created, user menu → API tokens. On earlier builds of this ticket: Server Update now, ☆ "Save to This computer", context menu → Copy path. "Stop" was not clicked: it is enabled only while an Update runs, and the demo's were over too soon.

Found, not part of this ticket: after a Local Update the Hits on screen are not refreshed. The Index file has the new files and a restart shows them, but the GUI sends `IndexUpdated` only for Server Databases.

### Implementer, 2026-12-03 (second review follow-up)

The earlier note that saved-lines were "left as they are" no longer holds. A Saved search's hint stuck when no Hit was selected: `saved_data` made a new model per render, so the hovered row was destroyed, its `has-hover` never turned false, and `action-count` does not fire at 0. `saved_data` now updates `saved-lines` and `start-saved` in place (`rows::sync_model`); both row kinds have `changed tip` (hint follows a changed Query under the pointer, guarded by `has-hover`); and a shorter list clears the hint (`saved-count`, `start-saved-count`), for a hovered row that was removed. Tests: `popups.rs`, `hints` (sidebar and Start panel; the leave-after-render test failed first).
