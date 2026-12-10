# 08: Settings save every change at once

**What to build:** In the shared core Settings model, remove Apply / Discard and `apply_enabled`: each change is written when made (checkbox, choice) or when a text field is committed (focus leaves it, or Return). An invalid value shows its error under the field and is not written. Deleting or removing anything still asks first (07's dialogs; on the web the existing confirmations). A config file changed outside the window updates the shown values live; if the user is editing a field the outside change also touched, that field is marked and offers "Use the file's value" / "Keep mine". The web UI renders the same model: its Apply button goes too. See spec, Saving Settings.

**Blocked by:** 07

**Status:** ready-for-agent

- [ ] Core tests: a committed edit writes once; an invalid one does not write; an outside change while not editing is shown; an outside change to the field being edited marks it and both choices work
- [ ] A failed write shows the error and keeps the field's value for another try
- [ ] Web and desktop: no Apply button; wasm rebuilt
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
