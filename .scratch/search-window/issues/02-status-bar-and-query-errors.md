# 02: Status bar counts, Hit cap and malformed Queries

**What to build:** The view state carries a status bar: Hit count and time taken, or "1M+ — refine your Query" when the Hit cap is reached. A malformed Query (unbalanced parenthesis, bad `size:` value) produces an inline parse error and keeps the previous Hits instead of blanking the list. Empty results say "No Hits" and which Sources were searched; with no Source checked, the window says so.

**Blocked by:** 01

**Status:** done

- [x] Status bar shows Hit count and time taken
- [x] A capped result shows the "1M+ — refine your Query" message and is flagged as not complete
- [x] A malformed Query shows a parse error and leaves the previous Hits in place
- [x] Zero Hits shows "No Hits" plus the searched Sources
- [x] No checked Source shows a "no Source selected" state rather than an empty list

## Comments

- Done at model level. Capped status carries a `cap` arg (largest cap among capped Sources; local cap is the host's 10,000 `LOCAL_HIT_LIMIT`). Query errors carry a `QueryErrorKind`-based message id with a character `position`. `elapsed_ms` is per-Source search time (slowest checked Source), excluding debounce and pause. Slint rendering of the status bar and Query errors is search-window/16 pass 3.
