# 13: The Open with window opens in front of the search window

**What to build:**
- The Open with window (`crates/locate64-gui/src/worker.rs` `ask_handler`, an `OpenWithWindow`) is shown with `window.show()` and no position.
- On Windows it opens at the OS default position and can end up behind other windows. During the desktop-integration/11 manual check it looked as if Open with did nothing, until the window was found behind others.
- Show it centred over the search window and in front, with keyboard focus.
- Do the same for the "open many" confirmation (`ask_open_many`, `ConfirmWindow`), which is shown the same way.
- Keep the placement maths in a small pure function with a unit test: centring, and clamping when the search window is near a screen edge. The Slint calls stay thin.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] The Open with window opens centred over the search window and in front of it
- [ ] The "open many" confirmation does the same
- [ ] A unit test covers the placement function
- [ ] By hand, Windows: Open with on a Hit shows its window over the search window at once

## Comments

- 2026-12-05, orchestrator: filed from the desktop-integration/11 manual check, where it was noted as a small flaw. The user asked for it to be fixed.
