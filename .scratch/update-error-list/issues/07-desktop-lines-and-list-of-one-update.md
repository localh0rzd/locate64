# 07: Desktop: the error lines and "Show all…" belong to one Update

**What to build:** In the desktop's local Databases block the lines and the count of the last Update the app watched can stay while "Show all…" opens a newer stored list: "Update now" reports five paths, then a scheduled Update starts and ends within the idle poll (5 s), so the app never sees it. If that Update had no errors the old lines stay without a link. Story 10 of the spec forbids this for the Server's history ("an older Update's 50 lines are never paired with a newer full list"); the local block (`offer_error_lists` in `error_list_view.rs`) needs the same rule: when the stored Index is of another Update than the lines, the lines go and the count comes from the stored list. The summary line goes with the old lines.

**Blocked by:** none

**Status:** done

- [x] Tests: a newer Index with errors, a newer one without, the same Update, no Index, a list that cannot be read

## Comments

- The Index versions are read by the thread that already watches the Error lists, never while the window draws; a finished Update asks it for a scan at once. Until that scan has reported, and while an Update runs, no lines are removed.
- Versions are random and never used again, so an Update once left behind stays so for as long as the window is open.
- Not checked by hand in the running app.
