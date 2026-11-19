# 02: Status bar counts, Hit cap and malformed Queries

**What to build:** The view state carries a status bar: Hit count and time taken, or "1M+ — refine your Query" when the Hit cap is reached. A malformed Query (unbalanced parenthesis, bad `size:` value) produces an inline parse error and keeps the previous Hits instead of blanking the list. Empty results say "No Hits" and which Sources were searched; with no Source checked, the window says so.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Status bar shows Hit count and time taken
- [ ] A capped result shows the "1M+ — refine your Query" message and is flagged as not complete
- [ ] A malformed Query shows a parse error and leaves the previous Hits in place
- [ ] Zero Hits shows "No Hits" plus the searched Sources
- [ ] No checked Source shows a "no Source selected" state rather than an empty list
