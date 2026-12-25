# 05: Desktop: the footer, Esc, the close question, the marks and the button rule

**What to build:** In `crates/locate64-gui` (`ui/settings.slint`, `ui/widgets.slint`, `ui/pal.slint`, `settings_app.rs`, `settings_prompt.rs`):

**Footer and closing**
- Add a footer with one button at the right: neutral **Close**, or accent **Save** while something is pending, sending `FooterPressed`. Show "Saving, then closing…" while a Save waits.
- Esc in the Settings window and the title bar's × send `CloseRequested`. The close question is a modal on Slint's `Dialog`: **Keep editing** / **Discard** / **Save** (accent), with the pending items listed.
- Remove the stale "window's close" comment in `settings_prompt.rs`.

**Removed buttons**
- Web links' Save, Schedule's Set, the Public URL's Set and "Set limit".

**Marks**
- Draw "✓ Saved" (in `Pal.ok`), fading after about 2 s, and "Saving…" next to each field, check box and row (04).

**Button rule**
- One accent button per window, dialog and form, using our accent colour (`Pal.accent`) rather than the style's own primary colour, so the look is the same in light and dark and matches the web. Add an accent button and a danger button to `widgets.slint` and use them everywhere `primary: true` is set today, after checking each against the rule.
- Destructive confirm buttons are filled with `Pal.error`.
- Destructive ⋯ menu items are red where Slint's `MenuItem` allows it. Native menus on Windows and macOS may not: say what was possible.
- Close stays neutral everywhere (it is primary in two dialogs today).

See spec "The footer and closing" and "Buttons", and the prototype for the look.

**Blocked by:** 01, 02, 03, 04

**Status:** done

- [x] Focus rule (reviewer checks it): nothing appears, disappears or moves because focus moved. The footer's Close / Save label changes because text was typed, not because of focus.
- [x] Every surface has at most one accent button; destructive confirmations are red; row Remove buttons are neutral
- [x] Hand check (done with Xvfb + openbox, see Comments; asked for: private headless gnome-shell + Xwayland): light and dark, default and minimum size.
  - Each prototype walkthrough done in the real window: type and leave; Save with an open form; Server refuses during Save; Esc with typing pending; an invalid value; destructive actions.
  - Nothing clipped or overlapping.
- [x] CHANGELOG entry (with 06 if done together): the footer, the close question, no Set / Save buttons, the button rule

## Comments

What was not possible, or not done, on the desktop:

- Destructive items in a ⋯ menu are not red: Slint's `MenuItem` has no colour, on any platform. The confirmation that follows has the red button.
- No check under gnome-shell: it was not available. The hand check ran on Xvfb with openbox.
- The suggested Remap rules editor is not drawn on the desktop (settings-window/26), so its typed text is not tracked.
- The "new above" pill of the search window keeps the style's `primary`: it is not a window, dialog or form of this ticket.

2026-12-25, orchestrator: landed after two review rounds.

- Alt+F4: the window manager may take the focus before it asks to close. The field then saves as when it is left, and the window closes without a question. Nothing typed is lost; accepted.
- A Slint `show()` runs queued `changed` handlers. In `settings_app.rs` it must not be called while `OPEN` is borrowed; dialogs are queued and shown after the borrow.
- `src/keyboard.rs` uses `i-slint-core`, an internal crate pinned with `slint`: look at it at every Slint upgrade.
- A fading "Saved" can stay for up to 400 ms on the row that takes a removed row's place; accepted.
- Not checked: Windows, Wayland, an input method.
