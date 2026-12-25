# 03: Core: Schedule, Public URL and per-mount limits commit like every field

**What to build:** These three save on Return or focus loss instead of a Set button:
- **Schedule**: `ScheduleSetRequested` is sent when the time or hour text is committed. Changing the mode alone sets nothing until the text is committed. An invalid value shows its error and installs nothing. "Remove the timer" stays.
- **Public URL**: `AdminPublicUrlSet` on commit. While it waits for the Server it shows Saving…, and a refusal keeps the text (pending).
- **Per-mount thumbnail limits**: written on commit.

All three take part in pending (01). See spec "Saving".

**Blocked by:** 01

**Status:** done

- [x] Core tests for each:
  - committing a valid value acts once;
  - an invalid one does not act and is pending;
  - a refused Public URL is pending;
  - the Schedule mode change alone does nothing.
- [x] Nothing in the model still needs a separate "Set" event, or the ones left are documented as used only by the commit

## Comments

- 2026-12-25, orchestrator: landed after three review rounds.
  - Schedule and Public URL share `FieldCommit<T>` (`settings_window/field_commit.rs`): what is typed, what is on its way, and the newest commit queued behind it.
  - Return sends a refused or failed value again; leaving the field does not. The hosts send `…Edited` before the commit on Return.
  - A Public URL queued behind a failed one is always sent, because a failed answer does not say whether the Server took it.
  - The old "Set" events are left only as the commit.
  - Desktop: the timer's status and the Public URL's hint now stand on their own lines below the controls (they overlapped the next row), and "Saving…" and errors have reserved lines.
  - Checked with screenshots in light and dark, default and minimum size. No real timer was installed: a stand-in for the CLI answered. At the minimum size the right-hand buttons of "Indexed folders" reach under the scroll bar; left for 05.
