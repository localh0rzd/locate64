# 03: Core: Schedule, Public URL and per-mount limits commit like every field

**What to build:** These three save on Return or focus loss instead of a Set button:
- **Schedule**: `ScheduleSetRequested` is sent when the time or hour text is committed. Changing the mode alone sets nothing until the text is committed. An invalid value shows its error and installs nothing. "Remove the timer" stays.
- **Public URL**: `AdminPublicUrlSet` on commit. While it waits for the Server it shows Saving…, and a refusal keeps the text (pending).
- **Per-mount thumbnail limits**: written on commit.

All three take part in pending (01). See spec "Saving".

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Core tests for each:
  - committing a valid value acts once;
  - an invalid one does not act and is pending;
  - a refused Public URL is pending;
  - the Schedule mode change alone does nothing.
- [ ] Nothing in the model still needs a separate "Set" event, or the ones left are documented as used only by the commit
