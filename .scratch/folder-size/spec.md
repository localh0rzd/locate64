# Spec: Folder size

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §3, §4, §6 and ADR-0004, ADR-0007, ADR-0010.

## Problem Statement

When I search for files, directories show up as Hits with no size. I can see that a file is 40 GB, but not that the folder holding a season of a show is 300 GB, or which of my backup folders is the big one. To find out, I have to leave locate64 and run `du` or open a disk-usage tool, which re-reads the disk that locate64 has already indexed. On a Server, I'd also expect folder totals to respect what I'm allowed to see: a total must not hint at content hidden from me.

## Solution

Every directory Hit carries a **Folder size**: the total size of all Entries under it that the viewer can see, plus a per-folder Entry count. It is derived from the Index whenever the Index (or an Export, or a Synced index) is loaded, and never stored in an Export or synced. Users see it in the Size column, can sort by it with files mixed in, can filter folders by it with `type:dir size:>…`, see it in the Preview pane ("Folder · N Entries · Folder size"), and it counts toward the selection total in the status bar. Tooltips call it "indexed size" so it is not mistaken for `du`.

## User Stories

1. As a user, I want directory Hits to show a Folder size in the Size column, so that I can see how big a folder is without leaving locate64.
2. As a user, I want Folder size to include everything beneath the folder at any depth, so that the number reflects the whole subtree.
3. As a user, I want sorting by Size to mix folders and files in one order, so that I can find the biggest things regardless of their type.
4. As a user, I want to query `type:dir size:>100G`, so that I can find large folders directly.
5. As a user, I want `size:` without `type:dir` to keep matching files only, so that existing Queries do not suddenly return folders.
6. As a user, I want `size:` ranges and units (e.g. `type:dir size:10G..50G`) to work on Folder size the same way they work on file size, so that I don't have to learn a second syntax.
7. As a user, I want `type:dir size:<1K` to find empty or near-empty folders, so that I can clean up.
8. As a user, I want an empty directory to have a Folder size of 0 and an Entry count of 0, so that empty folders are recognizable.
9. As a user, I want the Preview pane for a folder to show "Folder · N Entries · Folder size", so that I get the totals at a glance.
10. As a user, I want the status bar's selection total to count selected folders with their Folder size, so that I know how much I am about to copy or delete.
11. As a user, I want a folder and a file inside it both selected to be counted as the user sees them (each Hit's own size), so that the status bar is predictable.
12. As a user, I want a tooltip that calls the value "indexed size", so that I understand it may differ from `du`.
13. As a user, I want Folder size to count apparent file length, not allocated blocks, so that it matches the file sizes I see in the list.
14. As a user, I want symlinks to count as 0 and never be followed, so that totals are not inflated or infinite.
15. As a user, I want excluded subtrees and other filesystems (which aren't indexed) to be absent from totals, so that the number matches what the Database covers.
16. As a user, I want each hard link counted once per link, so that the behaviour is simple and consistent, accepting it may exceed real disk usage.
17. As a user, I want Folder size to be correct immediately after an Update, so that the numbers reflect the new Index version.
18. As a user of a Synced index, I want Folder size computed after each sync, so that the numbers match the Synced Index version.
19. As a user of a Synced index, I want Folder size available while the Server is unreachable, so that offline search is as useful as online.
20. As a restricted User, I want Folder size to include only Entries my Rule set can see, so that the numbers are consistent with what I can browse.
21. As an Admin, I want folder totals never to reveal the size of content hidden from a User, so that Access rules do not leak information through sizes.
22. As a restricted User doing Server search, I want the same Folder size I'd see after syncing the same Export, so that Server search and Local search agree.
23. As a restricted User, I want folder totals for directories that contain hidden subtrees to exclude those subtrees, so that I never see a total larger than the sum of what I can open.
24. As a client syncing an Export, I want a single file change not to change any Chunk other than the one containing that file, so that sync stays cheap (Folder size is not in the Chunk stream).
25. As a web user doing Local search, I want Folder size computed in the browser after loading the Synced index, so that it works the same as on native.
26. As a web user, I want the Folder size pass to be fast enough not to visibly delay the first search, so that loading a Synced index stays responsive.
27. As a native user with a large local Database (10M Entries), I want the Folder size pass to take tens of milliseconds, so that opening an Index stays instant.
28. As a native user, I want Folder size optionally cached next to my local Index file, so that it doesn't need recomputing every time I open the Database.
29. As a native user, I want a cached Folder size to be recomputed whenever the Index version changes, so that a stale cache is never shown.
30. As a CLI user, I want `locate64 search` columns output to show Folder size for directories, so that I can use it in the terminal.
31. As a CLI user, I want JSON/NDJSON output to include Folder size and Entry count for directory Hits, so that scripts can use them.
32. As a CLI user, I want `locate64 search 'type:dir size:>1G'` to work, so that I can find big folders in scripts.
33. As a user in Streaming mode, I want directory Hits to arrive with their Folder size, so that client-side sorting by Size is correct as Hits stream in.
34. As a user narrowing a complete result locally, I want `type:dir size:` narrowing to use the Folder sizes already received, so that no server round trip is needed.
35. As a user with multiple Sources, I want each folder's Folder size computed within its own Source, so that same-named folders from different Sources are not merged.
36. As a mobile web user, I want the two-line row to show Folder size for folders in the "path · size · date" line, so that phones get the same information.
37. As a keyboard user, I want sorting by Size and opening the Preview pane to work as for files, so that folders need no special handling.
38. As a screen-reader user, I want the Size cell of a folder to be announced with its value, so that the information is available best-effort.
39. As a user, I want a Root's top directory to show the total of the whole Root, so that I can see how big each Root is.
40. As a restricted User whose allowed subtree is deep inside a Root, I want my topmost visible directory to show only my allowed content, and no ancestors outside my subtree to appear, so that nothing above my subtree leaks.
41. As a user, I want the Entry count to count all Entries (files, directories, symlinks) under the folder at any depth, excluding the folder itself, so that the number is well defined.
42. As a developer of a client, I want Folder size exposed by the core the same way as the file size field, so that GUI, web and CLI only render it.

## Implementation Decisions

- **Where it lives:** Folder size and per-folder Entry count are computed in `locate64-core` and exposed as part of a loaded Index's view of an Entry. GUI, web (via `locate64-wasm`), CLI and Server only render or serialize what core returns. No client computes it itself.
- **Derived, never stored in an Export or synced** (ADR-0010). It is not part of the Chunk stream and not in the Chunk list. A file change therefore dirties only the Chunk that holds that file, preserving ADR-0004.
- **Algorithm:** one backwards pass over Entries in stable path order. Each Entry adds its own size (files: file length; directories: their accumulated Folder size; symlinks: 0) and an Entry count of 1 plus its own accumulated count to its parent, located via the positional parent reference. O(n) time, one u64 and one count per directory. Target ~20–50 ms for 10M Entries natively.
- **When it runs:** wherever an Index is loaded — after an Update, after a sync (native and WASM), and on the Server when it builds each Rule set's Export. Because it runs on the filtered Export, totals only ever include Entries that Rule set can see (ADR-0007). Server search for a User reads Folder size from that User's Rule-set view, never from the unfiltered Index.
- **Native cache:** native local Databases may persist the derived columns in a file next to the local Index file, keyed to the Index version; a mismatch triggers recomputation. Synced indexes and Exports never carry it.
- **Counting rules:** apparent size (file length), not allocated blocks. Symlinks are 0 and not followed. Excluded subtrees and other filesystems are not indexed and so not counted. Hard links are counted once per link (no inode column; ADR-0010 rejected `du`-style dedup for v1). The UI labels the value "indexed size" in tooltips.
- **Query language:** `size:` keeps its existing meaning (files only). Combined with `type:dir`, it matches directories by Folder size, with the same operators, ranges and units. The parser and engine live in core and are shared by every client.
- **Sorting:** sorting by Size uses Folder size for directories and size for files, in one order. Ranked order is unaffected.
- **Server API:** directory Hits in `/api/v1` search responses (paged and NDJSON streaming) carry Folder size and Entry count fields alongside size. They are computed from the requesting User's Rule-set view.
- **CLI output:** columns output shows Folder size in the size column for directories; JSON/NDJSON adds Folder size and Entry count for directory Hits.
- **UI surfaces** (design.md §6): Size column (Folder size for folders), Preview pane "Folder · N Entries · Folder size", status-bar selection total counting folders with their Folder size, "indexed size" tooltip, mobile two-line row.

## Testing Decisions

- **One seam: the `locate64-core` public API.** Tests build an Index from an in-memory fixture tree of Entries, optionally filter it into an Export for a Rule set, load it, run a Query string, and assert on the returned Hits (Folder size, Entry count, order). No other seam is added; UI, Server and CLI only render what this API returns.
- **A good test** checks external behaviour only: Query in, Hits out. It does not inspect the derived column's layout, the pass's internals, or the cache format.
- **Cases to cover through the seam:**
  - nested trees: totals at every depth, Root totals, empty directories (0 / 0);
  - symlinks count 0; hard links counted per link;
  - `type:dir size:>X`, ranges, units, `size:<…` for empty folders; `size:` without `type:dir` still matches files only;
  - sort by Size mixes folders and files correctly;
  - Rule-set filtering: a directory with a denied subtree shows only the allowed total; no ancestors outside an allowed subtree appear; a restricted and an unrestricted view of the same Index give different totals;
  - loading the same Export twice (as a sync would) gives identical Folder sizes; a new Index version with one changed file updates all its ancestors' totals;
  - a cached native Index with a stale Index version recomputes rather than returning old totals.
- **Performance:** a benchmark (not a pass/fail unit test) for the pass at 10M Entries natively and in WASM, tracked against the 20–50 ms native target.
- **Prior art:** none yet — the repo has no code. These will be the first core tests and should set the pattern of fixture-tree → Index → Query → Hits.

## Out of Scope

- `du`-style deduplication of hard links (needs an inode column; ADR-0010).
- Allocated-block / on-disk size.
- Storing Folder size in Exports or syncing it.
- Folder size for directories outside the indexed Roots or across excluded subtrees.
- Incremental update of Folder size from change journals (comes with ADR-0009's later scanner backends; v1 recomputes the full pass).
- Disk-usage visualisations (treemaps, sunbursts).
- The rest of the search window layout, beyond the surfaces that show Folder size.

## Further Notes

- The UI wording "indexed size" is deliberate: totals can differ from `du` because of hard links, sparse files, block sizes and exclusions.
- WASM performance of the pass depends on the browser; benchmark early alongside the WASM scan-speed risk in design.md §8.
- The per-folder Entry count comes from the same pass at no extra traversal cost.
