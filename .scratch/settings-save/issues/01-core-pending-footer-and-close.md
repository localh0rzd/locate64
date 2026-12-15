# 01: Core: pending work, the footer's Close / Save and the close question

**What to build:** In the shared core Settings model (`crates/locate64-core/src/settings_window.rs`), track what is **pending**:
- a field whose typed text is not committed (still being typed, invalid, or refused by the Server);
- an inline Server Database or Access rule form with something typed in it.

New Web link rows join this in 02. The view tells the host whether the footer reads Close or Save, and whether a Save is under way ("Saving, then closing…").

**`FooterPressed`:**
- With nothing pending, it closes as today: it waits for writes already in flight, then sends `CloseWindow`.
- Otherwise it commits every pending field and submits every open form with content (empty ones are closed), waits for the answers, then closes. If anything is invalid, refused or fails, it stays open with the errors where they belong and keeps what succeeded.

**`CloseRequested`** (Esc, title bar ×, the web's backdrop):
- With nothing pending, it closes.
- Otherwise the view carries a close question listing what is pending, answered by `CloseQuestionAnswered { Save | Discard | KeepEditing }`. Save does exactly what `FooterPressed` does. Discard drops the typed text and open forms, then closes.

This replaces the current close, which commits valid typed text and drops forms silently. Keep its handling of a failed write (`close_after_failure`) only where it still fits, and say what changed. See spec "The footer and closing", ADR-0019, and the prototype's `Model` (`prototype/settings-save/index.html` on branch `prototype/settings-save`).

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Core tests:
  - Close vs Save:
    - typing makes it Save; committing makes it Close;
    - an invalid commit stays Save;
    - an open empty form is Close; one with content is Save.
  - `FooterPressed` with nothing pending closes.
  - `FooterPressed` with:
    - a config field: writes it and closes;
    - a form: submits it and closes only after the Server answers;
    - an invalid field: does not close and shows the error;
    - a refused form plus a valid config field: the config field is written, the form keeps its text and error, the window stays open.
  - `CloseRequested`:
    - with nothing pending closes;
    - with something pending asks;
    - each answer does what it says;
    - Discard writes nothing.
- [ ] `tests/settings_window_model.rs` (seeded random) knows the new events; run a wide sweep (`MODEL_SEEDS`)
- [ ] Desktop and web still build. They keep sending `CloseRequested` for every close until 05 and 06 draw the footer and the question.
