# 08: Settings save every change at once

**What to build:** In the shared core Settings model, remove Apply / Discard and `apply_enabled`: each change is written when made (checkbox, choice) or when a text field is committed (focus leaves it, or Return). An invalid value shows its error under the field and is not written. Deleting or removing anything still asks first (07's dialogs; on the web the existing confirmations). A config file changed outside the window updates the shown values live; if the user is editing a field the outside change also touched, that field is marked and offers "Use the file's value" / "Keep mine". The web UI renders the same model: its Apply button goes too. See spec, Saving Settings.

**Blocked by:** 07

**Status:** done

- [x] Core tests: a committed edit writes once; an invalid one does not write; an outside change while not editing is shown; an outside change to the field being edited marks it and both choices work
- [x] A failed write shows the error and keeps the field's value for another try
- [x] Web and desktop: no Apply button; wasm rebuilt
- [x] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping

## Comments

- 2026-12-14, orchestrator: built; four review rounds. Only the hand check is left, so the status stays ready-for-agent (as for 01 and 03-07).
- How it works: `FieldEdited` only records typing; `FieldCommitted` (Return, focus loss) and every discrete change go through `save()`. `plan()` judges each field alone and takes refused ones back, so an invalid field never holds back or leaks into another write. `refused_write` is the last check: a config that loads is never replaced by one that doesn't (not reachable through events today, so its handling in a close has no test). Text only typed is never written by an outside reload, an unrelated save or a close while its field is in conflict; "Keep mine" / "Use the file's value" decide.
- Closing waits for the pending writes (so a confirmed Index deletion is not lost). After a failed write the window stays open once with the error; the next request tries again and closes on either answer; one more closes at once.
- `tests/settings_window_model.rs` is a seeded random test of the model (40 seeds; `MODEL_SEEDS=n` runs more, `MODEL_SEED=n` one). Run a wide sweep after changing `plan`, `take_back`, `restore` or the merge of outside changes.
- Known limits: with a Database the file already has invalid, the parser reports only the first problem. An outside edit within the poller's 1 to 2 s gap can still be overwritten: 17.
- For the hand check: the space reserved under each text field for its error, the elided one-line errors with a tooltip, the error strip above the page, the conflict row, and the cursor and focus while a save happens.

- 2026-12-14, orchestrator: hand check passed (private headless GNOME + Xwayland, light and dark, default and minimum size); what it found is in ticket 18. Seen: a value is written on Return; an invalid name shows its error and is not written; an outside change to a Scan path being edited shows "Changed in the file to…", and both choices do what they say; a failed write shows the error above the page and keeps the value. The History limit and other General fields have no conflict mark: 18. Done.
