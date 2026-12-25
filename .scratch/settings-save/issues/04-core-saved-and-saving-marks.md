# 04: Core: "✓ Saved" and "Saving…" per field

**What to build:** The view says, per field, check box, choice and Web link row, whether it was **just saved** or is **saving** (sent, waiting for the Server). "Just saved" carries a sequence number or similar so the host can fade the mark after about 2 s and start it again for the next save. The fading is the host's business. Errors stay as they are. See spec "Saving".

**Blocked by:** 01

**Status:** done

- [x] Core tests:
  - a config write marks the field saved once it succeeds;
  - a Server write is saving until answered, then saved or not saved;
  - a second save of the same field gives a new mark;
  - a failed write gives no Saved mark.

## Comments

- 2026-12-25, orchestrator: landed after one review round.
  - All marks are in one map, `ViewState.marks`, keyed by `SavedKey::id()` (`settings_window/save_marks.rs` has the table and the rules for hosts). A host shows a "Saved" only when its `seq` is above the highest it has seen in any view.
  - A config field is marked when a write that holds its value is reported written, so failed, refused and replaced writes give no mark.
  - No marks: removed rows, forms that close, creations, actions, the `locate64://` toggle.
  - The older `saving` fields (`PublicUrlView`, `ServerGlobalExclusionsView`, `WebLinkListView`) can go once both hosts draw from the marks (05, 06).
