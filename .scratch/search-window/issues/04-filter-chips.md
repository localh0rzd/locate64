# 04: Filter chips in two-way sync with the Query

**What to build:** The view state projects the parsed Query onto chips: Type, Size, Modified, Ext always shown; Created, Path, Regex, Case, Fold via "+ filter". Setting or clearing a chip performs a minimal text edit on the Query (insert, replace or remove one modifier) that preserves the rest of the text and the cursor. Typing a modifier lights its chip. A modifier the chip can't represent (inside `OR`, negated, repeated) shows the chip as "custom", and editing a custom chip points the user to the Query.

**Blocked by:** 01

**Status:** done

- [x] Setting a chip writes its modifier into the Query; clearing removes only that modifier
- [x] Unrelated Query text and cursor position survive chip edits
- [x] A typed modifier lights up the matching chip with its value
- [x] Modifiers under `OR`, negation or other unsupported positions show the chip as "custom"
- [x] "+ filter" exposes Created, Path, Regex, Case and Fold chips
- [x] Chip projection reuses the core Query parser; no second parser

## Comments

- Done at model level (`search_window/chips.rs`). Events `ChipSet`, `ChipCleared`, `FilterChipAdded`, `CursorMoved`; view state `chips`, `filter_menu`, `cursor` (char offset), `chip_notice`. Type, Size, Modified, Ext always shown; Created, Path, Regex, Case, Fold via "+ filter".
- Projection reads the core Query AST; a chip is "custom" when its modifier repeats or sits under OR, negation or a group, and editing it is refused with notice `chip-custom-edit-in-query`.
- Edits are minimal text edits through the `QueryChanged` path; a root OR is parenthesised before appending; every edit is re-parsed and a malformed result is refused with `chip-invalid-value`. Chip edits are ignored while the typed Query is malformed. A cursor at the end follows an appended modifier.
- Rendering and pushing `query`/`cursor` back into the Query field land in search-window/16 pass 3.
