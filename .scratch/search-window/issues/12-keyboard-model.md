# 12: Keyboard model

**What to build:** Platform-neutral key events (key + modifiers) map to state changes and host commands: typing anywhere goes to the Query; ↓ moves into results; Esc returns to the Query or cancels a Stream; Enter opens; Ctrl+Enter opens the containing folder; Ctrl+C copies paths; Space toggles Preview; Shift+F10 / Menu key opens the context menu; Ctrl+L focuses the Query; Ctrl+S saves the search; Ctrl+B toggles the sidebar; Ctrl+1/2/3 switch views. On macOS, Cmd replaces Ctrl. Focus is part of the view state.

**Blocked by:** 07, 11

**Status:** ready-for-agent

- [ ] Each documented shortcut produces the expected command or state change
- [ ] With the macOS platform input, Cmd variants work and Ctrl variants don't trigger them
- [ ] Printable keys while results are focused go to the Query
- [ ] Focus location (Query, results, panel) is reported in the view state
