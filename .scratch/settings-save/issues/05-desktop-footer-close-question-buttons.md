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

**Status:** ready-for-agent

- [ ] Focus rule (reviewer checks it): nothing appears, disappears or moves because focus moved. The footer's Close / Save label changes because text was typed, not because of focus.
- [ ] Every surface has at most one accent button; destructive confirmations are red; row Remove buttons are neutral
- [ ] Hand check (private headless gnome-shell + Xwayland): light and dark, default and minimum size.
  - Each prototype walkthrough done in the real window: type and leave; Save with an open form; Server refuses during Save; Esc with typing pending; an invalid value; destructive actions.
  - Nothing clipped or overlapping.
- [ ] CHANGELOG entry (with 06 if done together): the footer, the close question, no Set / Save buttons, the button rule
