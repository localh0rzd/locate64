# 13: The Open with window opens in front of the search window

**What to build:**
- The Open with window (`crates/locate64-gui/src/worker.rs` `ask_handler`, an `OpenWithWindow`) is shown with `window.show()` and no position.
- On Windows it opens at the OS default position and can end up behind other windows. During the desktop-integration/11 manual check it looked as if Open with did nothing, until the window was found behind others.
- Show it centred over the search window and in front, with keyboard focus.
- Do the same for the "open many" confirmation (`ask_open_many`, `ConfirmWindow`), which is shown the same way.
- Keep the placement maths in a small pure function with a unit test: centring, and clamping when the search window is near a screen edge. The Slint calls stay thin.

**Blocked by:** none

**Status:** done

- [x] The Open with window opens centred over the search window and in front of it
- [x] The "open many" confirmation does the same
- [x] A unit test covers the placement function
- [x] By hand, Windows: Open with on a Hit shows its window over the search window at once

## Comments

- 2026-12-05, orchestrator: filed from the desktop-integration/11 manual check, where it was noted as a small flaw. The user asked for it to be fixed.
- 2026-12-05, orchestrator: done.
  - **Change:** new `window_placement.rs` holds the pure `centred_position` (centre over the parent's outer rectangle, clamped to the monitor's work area) and `centre_over`, which measures with `GetWindowRect` / `GetMonitorInfoW` and calls `SetForegroundWindow`. `worker.rs` `place_over` runs it after `show()` for the `OpenWithWindow` and the `ConfirmWindow`.
  - **Why a retry:** the dialog's OS window only exists a few event-loop turns after `show()`, so the first try never placed it. `place_over` retries every 10 ms on a real `slint::Timer`, up to 50 times. It stops if the dialog was answered or hidden, and logs once if the window never appears. The dialog comes to the front even when the search window can't be measured. Only the move needs it.
  - **Tests:** five unit tests for `centred_position` in `tests/window_placement.rs` cover centring, clamping at each edge and a child larger than the screen.
  - **By hand, Windows,** with the search window at 1120,0–1970,1150 (centre 1545,575):
    - The open-many confirmation (Ctrl+A on 12 Hits, Enter) opened at 1377,507–1713,642, centre 1545,574.5, in the foreground.
    - Open with from the context menu opened at 1377,503–1713,646, centre 1545,574.5, in the foreground.
    - Open with from the bottom bar opened centred and in front.
  - **Off Windows** the placement is best effort. The outer rectangle mixes Slint's outer position with its inner size, there is no work-area clamp, and on Wayland the position means nothing.
  - **Outside this ticket:** Escape does not close the Open with window. The open-many confirmation does close on Escape.
