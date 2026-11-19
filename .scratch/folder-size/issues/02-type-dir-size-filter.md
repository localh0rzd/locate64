# 02: `type:dir size:` filters folders by Folder size

**What to build:** A Query that combines `type:dir` with `size:` matches directories by their Folder size, with the same operators, ranges and units as file `size:`. `size:` on its own keeps its existing meaning and still matches files only. The parser and engine live in core and are shared by every client. Build the `size:` modifier here if it doesn't exist yet.

**Blocked by:** 01 (Folder size and Entry count on directory Hits)

**Status:** done

- [x] `type:dir size:>X` returns only folders whose Folder size is greater than X
- [x] Ranges and units work, e.g. `type:dir size:10G..50G`
- [x] `type:dir size:<1K` finds empty and near-empty folders
- [x] `size:>X` without `type:dir` still returns files only, never folders
- [x] Tested through the core API with fixture trees
