# 12: Keyboard model

**What to build:** Platform-neutral key events (key + modifiers) map to state changes and host commands: typing anywhere goes to the Query; ↓ moves into results; Esc returns to the Query or cancels a Stream; Enter opens; Ctrl+Enter opens the containing folder; Ctrl+C copies paths; Space toggles Preview; Shift+F10 / Menu key opens the context menu; Ctrl+L focuses the Query; Ctrl+S saves the search; Ctrl+B toggles the sidebar; Ctrl+1/2/3 switch views. On macOS, Cmd replaces Ctrl. Focus is part of the view state.

**Blocked by:** 07, 11

**Status:** done

- [ ] Each documented shortcut produces the expected command or state change
- [ ] With the macOS platform input, Cmd variants work and Ctrl variants don't trigger them
- [ ] Printable keys while results are focused go to the Query
- [ ] Focus location (Query, results, panel) is reported in the view state

## Comments

**Implementation notes (search-window/12):** `SearchWindowEvent::KeyPressed { key: Key, modifiers: Modifiers }` replaces `EscapePressed` (removed; one path). `Platform.macos` selects Cmd (`meta`) instead of Ctrl. `FocusChanged(Focus)` lets the host report mouse/Tab focus; `ViewState.focus` is `Query | Results | Panel`, plus `focused_hit`, `context_menu_open`, `view_mode`, `preview_open`. The model claims only keys that are not text editing: in the Query field printable keys, Ctrl+C and Ctrl+A stay with the host's text field; in the results a printable key (no Ctrl/Cmd) appends to the Query and moves focus there.
- Esc priority: close the context menu, close History, cancel a running stream, then return focus to the Query. So in the results during a stream, the first Esc cancels (story 36) and a second returns to the Query (story 71).
- Down in the Query: opens History when the Query is empty (story 8), does nothing while History is open (the dropdown moves its own highlight), otherwise moves into the results and selects the first row. Up/Down in the results move the selection; Shift+Up/Down extend it from the range anchor (deferred from search-window/11). Keyboard moves do not count as "used" for History; clicks still do.
- Enter in the results opens, Ctrl+Enter opens the folder, Ctrl+C copies paths (all through `ActionInvoked` rules, so disabled actions do nothing). Ctrl+A selects all, Ctrl+H opens History, Ctrl+L focuses the Query, Ctrl+B toggles the sidebar (collapsing it moves Panel focus to the Query), Menu / Shift+F10 open the context menu for the focused Hit.
- Deferred to other tickets, minimal state only: Space toggles `preview_open` and Ctrl+1/2/3 set `view_mode` (`ViewMode`), nothing else exists yet (search-window/13 owns Preview target, thumbnail size, persistence; it should keep or reshape these two fields). Ctrl+S emits `SearchWindowCommand::SaveSearch { query }` for a non-empty well-formed Query; search-window/14 must extend it with view settings and local/account choice.
- A key typed from the results or the Panel appends at the end of the Query and moves the cursor there (Ctrl+Alt+character, i.e. AltGr on Windows, types too and is never a shortcut).
- The host can report a menu it closed itself with `ContextMenuDismissed`; the model also closes it on `HitClicked`, `SelectAll`, a focus change, a Query edit and `ActionInvoked`. A context-menu request for a Hit no longer shown is ignored.
- Not done: Home/End/PageUp/PageDown in the results; Up from the first row does not return to the Query; Tab / Shift+Tab traversal between Query, results and Panel (the host reports it with `FocusChanged`; keyboard navigation inside the sidebar and Action bar is a GUI concern for 16).
