# 04: Filter chips in two-way sync with the Query

**What to build:** The view state projects the parsed Query onto chips: Type, Size, Modified, Ext always shown; Created, Path, Regex, Case, Fold via "+ filter". Setting or clearing a chip performs a minimal text edit on the Query (insert, replace or remove one modifier) that preserves the rest of the text and the cursor. Typing a modifier lights its chip. A modifier the chip can't represent (inside `OR`, negated, repeated) shows the chip as "custom", and editing a custom chip points the user to the Query.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Setting a chip writes its modifier into the Query; clearing removes only that modifier
- [ ] Unrelated Query text and cursor position survive chip edits
- [ ] A typed modifier lights up the matching chip with its value
- [ ] Modifiers under `OR`, negation or other unsupported positions show the chip as "custom"
- [ ] "+ filter" exposes Created, Path, Regex, Case and Fold chips
- [ ] Chip projection reuses the core Query parser; no second parser
