# Spec: Local indexing and search core

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §2–§4 and §6 (CLI), and ADR-0001, ADR-0003, ADR-0006, ADR-0008, ADR-0009. Folder size is specified separately in `.scratch/folder-size/` (it adds Folder size on top of this spec's issue 00, the core walking skeleton; the rest of this spec grows that skeleton into the full core). The search window (`.scratch/search-window/`) consumes the Query parser and Hits defined here.

## Problem Statement

locate64 is designed but has no code. Every other piece (the search window, Folder size, the Server, Exports and sync, the web app's Local search) assumes that a Database can be updated into an Index and that a Query string can be evaluated against it to produce Hits. Today I can't index my disks and I can't search anything. I want what locate32/updatedb gave me, but better: run one command to index my Roots, then find any file by name, path, size or date in well under a second, with a query syntax that is the same everywhere locate64 runs, and with matches that work across accents and scripts when I ask for it.

## Solution

Build the indexing and search half of `locate64-core` and the two CLI commands that drive it locally:

- **Configuration:** a TOML config lists Databases, each with Roots (Scan path, Published path, exclusions) and options (stay on one filesystem, Transform).
- **Update:** `locate64 update [db…]` runs a parallel full scan of each Database's Roots, builds a new Index version in a separate file and swaps it in atomically. Searches that are already running keep the previous version.
- **Index:** columns in stable path order, memory-mappable natively and loadable from a byte buffer (for WASM), with a name blob, positional parent references and an optional Folded-name column.
- **Query language:** one grammar parsed in the core: bare terms, wildcards, path terms, negation, `OR`, parentheses and the modifiers `path:`, `ext:`, `type:`, `size:`, `modified:`, `created:`, `regex:`, `case:`, `fold:off`, `db:`, `source:`.
- **Search engine:** a multi-threaded scan of the name blob (ADR-0003) that returns Hits in Ranked order or sorted by a column.
- **Text matching:** NFC normalization and Unicode case folding always on, plus an optional per-Database ICU Transform applied at Update time into Folded names (ADR-0008).
- **CLI:** `locate64 search <query>` with convenience flags that translate into the Query language, and output as plain paths, NUL-separated paths, columns, JSON or NDJSON.

## User Stories

### Configuring Databases

1. As a user, I want to define named Databases in a TOML config, so that I can index different disks or areas separately.
2. As a user, I want a Database to cover one or more Roots, so that related trees (e.g. two media disks) are searched together.
3. As a user, I want glob exclusions per Root (e.g. `**/node_modules`, `**/.git`), so that noise is never indexed.
4. As a user, I want each Root to stay on one filesystem by default, so that indexing `/` doesn't wander into `/proc`, network mounts or other disks.
5. As a user, I want a per-Database option to cross filesystem boundaries, so that I can index a tree that deliberately spans mounts.
6. As a user, I want to give a Root a Published path that differs from its Scan path, so that a Root scanned inside a container is shown under the host path.
7. As a user who doesn't need that, I want the Published path to default to the Scan path, so that the simple case needs no extra config.
8. As a user, I want to choose a Transform per Database (none, accent folding, transliteration, or a custom transform ID), so that I can find `café` by typing `cafe` and `Москва` by typing `moskva`.
9. As a user, I want a clear error when the config names an unknown Transform, a missing Root or an invalid exclusion glob, so that I can fix the config before an Update runs for nothing.
10. As a user, I want the config in my platform's usual config directory, with a `--config` override, so that it is easy to find and easy to script.

### Updating

11. As a user, I want `locate64 update` to update every configured Database, so that one command refreshes everything.
12. As a user, I want `locate64 update <db…>` to update only the named Databases, so that I can refresh one disk quickly.
13. As a user, I want the Update to scan in parallel, so that large trees are indexed as fast as the disks allow.
14. As a user, I want each Entry to record its name, parent, size (files only), modified time, birth time where the OS provides it, type (file, directory, symlink) and flags (hidden, system, readonly, symlink), so that I can search and sort by them.
15. As a user, I want names stored NFC-normalized with their original casing, so that results look exactly like the file names on disk.
16. As a user, I want symlinks recorded as symlinks and never followed, so that loops and duplicate trees can't blow up the Index.
17. As a user, I want unreadable directories and files skipped and reported with a count (and the paths at a verbose level), so that one permission error doesn't abort the whole Update.
18. As a user, I want an Update whose Root is missing or unmounted to fail for that Database and keep its previous Index version, so that an unplugged disk doesn't wipe its Index.
19. As a user, I want the new Index version written to a separate file and swapped in atomically, so that a crash or Ctrl+C mid-Update never leaves a broken Index.
20. As a user, I want searches running during an Update to keep using the previous Index version, so that searching never blocks on or fails because of an Update.
21. As a user, I want a second Update of the same Database to refuse to start (or wait, with a flag) while one is running, so that two Updates can't race.
22. As a user, I want each Update to produce a new Index version identifier, so that clients and later features can tell Index versions apart.
23. As a user, I want the Update to print progress and a summary (Entries, time, errors), so that I know it worked and how long it took.
24. As a user, I want `locate64 update` to exit non-zero if any Database failed, so that scheduled runs and scripts can detect failure.
25. As a user who changes a Database's Transform, I want the next Update to produce Folded names with the new Transform, and searches before then to keep using the Transform the Index was built with, so that results never mix two Transforms.

### Query language

26. As a user, I want a bare term to match as a case-insensitive substring of the name, so that `report` finds `Q3-Report-final.pdf`.
27. As a user, I want `*` and `?` to turn a term into a whole-name glob, so that `*.mkv` matches names ending in `.mkv` and not `foo.mkv.part`.
28. As a user, I want a term containing a path separator to match against the full Published path, so that `photos/2024` finds Entries under such folders.
29. As a user, I want several terms ANDed, so that `invoice 2024 pdf` narrows step by step.
30. As a user, I want `-term` to exclude matches, so that `*.mkv -sample` drops sample files.
31. As a user, I want `OR` and parentheses, so that `(*.jpg OR *.png) -thumb` works.
32. As a user, I want `path:` to restrict Hits to a subtree or path substring, so that I can search inside one area.
33. As a user, I want `ext:mkv` (and `ext:mkv,mp4`), so that I can filter by extension without a glob.
34. As a user, I want `type:file|dir|link`, so that I can find only folders or only symlinks.
35. As a user, I want `size:` with `>`, `<`, ranges (`1M..10M`) and units (K, M, G, T, binary multiples), so that `size:>1G` finds big files.
36. As a user, I want `size:` alone to match files only, and to match folders by Folder size when combined with `type:dir`, so that size filters do what I mean (per the Folder size spec).
37. As a user, I want `modified:` and `created:` with dates (`2024`, `2024-03`, `2024-03-15`), ranges and relative values (`7d`, `<2w`), so that I can find recent or old files.
38. As a user on a filesystem without birth time, I want `created:` to exclude Entries that have no birth time rather than error, so that the Query still works across mixed Roots.
39. As a user, I want `regex:` for a regular expression on the name (or the path when it contains a separator), so that I can express what globs can't.
40. As a user, I want `case:` to make a term or the Query case-sensitive, so that I can tell `README` from `readme`.
41. As a user, I want `fold:off` to stop terms matching Folded names, so that I can search for exact accented spellings.
42. As a user with several Databases, I want `db:name` to restrict the Query to that Database, so that I can search one disk.
43. As a user, I want `source:` accepted by the parser (meaning "local" for now), so that Queries written for multi-Source clients still parse locally.
44. As a user, I want the Query language case-insensitive in its keywords and modifiers, so that `OR`, `or`, `Size:` all work.
45. As a user, I want quoted terms (`"my file"`) to match literally, including spaces and characters that would otherwise be syntax, so that I can search for any name.
46. As a user, I want a malformed Query to produce an error that names the problem and its position, so that I can fix it quickly.
47. As a user, I want every client (CLI, GUI, web, Server) to parse Queries the same way, so that a Query copied between them means the same thing.

### Text matching

48. As a user, I want matching to apply NFC normalization and Unicode case folding to both names and Query terms, so that `ÄRGER` finds `ärger` and differently composed accents match.
49. As a user of a Database with a Transform, I want a term to match the original name or the Folded name by default, so that `cafe` finds `café` without losing exact matches.
50. As a user, I want Query terms run through the same Transform as the Index, so that `Москва` and `moskva` both find `Москва`.
51. As a user, I want each Hit to say whether it matched only through its Folded name, and carry the Folded name, so that UIs can show the ≈ marker.
52. As a user, I want each Hit to carry the ranges of the name and path that matched, so that UIs can highlight them.

### Results

53. As a user, I want Hits in Ranked order by default (exact name matches, then prefix, then substring, ties broken by path), so that the most likely file is first.
54. As a user, I want to sort by name, path, size, modified or created, ascending or descending, so that I can find the biggest or newest files.
55. As a user, I want sorting to be stable and deterministic, so that the same Query on the same Index version always gives the same order.
56. As a user, I want each Hit to expose its Database, Published path, name, size (or Folder size for folders), timestamps, type and flags, so that every client can render it without going back to the Index.
57. As a user, I want a limit (e.g. `-n 100`) and a count-only mode, so that huge result sets stay manageable in the terminal.
58. As a user, I want searching 10M Entries to take under 100 ms natively, so that results feel instant.
59. As a user with several Databases, I want one search across all of them by default, merged into one list, so that I don't search each one separately.
60. As a user whose Database has never been updated, I want search to say so (and suggest `locate64 update`), so that "no Index" isn't mistaken for "no Hits".

### CLI search

61. As a CLI user, I want `locate64 search <query>` to accept the Query language directly, so that the CLI and the GUI share one syntax.
62. As a CLI user, I want convenience flags (e.g. `--ext`, `--type`, `--size`, `--modified`, `--db`, `-i`/`--case`) translated into the Query, so that common filters are quick to type.
63. As a CLI user, I want plain paths, one per line, by default, so that output pipes into other tools.
64. As a CLI user, I want `-0` for NUL-separated output, so that `xargs -0` handles any file name safely.
65. As a CLI user, I want a columns format (size, modified, path), so that I can read results at a glance.
66. As a CLI user, I want JSON and NDJSON output with every Hit field, so that scripts get structured data.
67. As a CLI user, I want exit status 0 with Hits, 1 with no Hits and 2 on errors, so that scripts can branch on the result like `grep`.
68. As a CLI user, I want `--sort` and `--reverse`, so that I can get the largest or newest files first.

### Portability

69. As a user on Windows, macOS, Linux (x86-64, ARM64) or FreeBSD, I want update and search to work the same, so that one tool covers all my machines.
70. As a web user (later), I want the same search engine compiled to WASM to search a Synced index, so that Local search behaves exactly like native search.

## Implementation Decisions

- **Modules in `locate64-core`** (deep modules with small interfaces; names indicative):
  - **Config:** parses and validates the TOML Database/Root/option config into typed Database definitions. Validation (unknown Transform, invalid glob, Published path rules, overlapping (equal or nested) Scan paths within one Database) happens here, before any scan.
  - **Scanner:** given a Database definition, walks its Roots in parallel and yields Entries. It records symlinks without following them, stays on one filesystem unless told otherwise, applies exclusions, and collects per-path errors. The walk is an implementation detail; the interface is "Database definition in, Entries + error report out". It reads through the Scan path and emits Published paths (ADR-0006).
  - **Index builder / writer:** takes Entries, sorts them into stable path order (depth-first, sorted by name), and writes the columns (positional parent references, size, mtime, btime, type, flags, name blob + offset column, optional Folded-name column) plus a header with the Index version, the Transform ID and the format version. It writes to a temporary file and atomically renames it into place.
  - **Index reader:** opens an Index from a memory map (native) or a byte buffer (WASM, and later Synced indexes). It is the hook where derived data (Folder size, per the Folder size spec) is computed on load. Readers hold their mapped version, so an atomic swap never disturbs running searches.
  - **Query parser:** turns a Query string into an AST of terms, negations, `OR` groups and typed modifiers, with byte positions for errors and for the search window's chip sync. It is shared by every client, including the search-window model, so it must expose the AST and term positions publicly.
  - **Search engine:** evaluates a parsed Query against one or more loaded Indexes and returns Hits with match ranges, the Folded-name flag, and the Ranked-order class. Name terms are matched by a multi-threaded scan of the name blob (and the Folded-name column when present) with no auxiliary index (ADR-0003); structural filters (size, time, type, path) are evaluated on columns. On wasm32 the same code runs single-threaded.
  - **Transform:** a core `Transform` trait with an ICU4X implementation behind it, pinned to a specific `icu_experimental` version (ADR-0008). Presets map to BCP-47 T-extension IDs (accent folding: `und-t-und-latn-d0-ascii`); custom IDs are accepted only if compiled into the build.
- **Normalization:** NFC + Unicode case folding are applied to names at Update time (folded copy used for matching; original casing kept for display) and to Query terms at parse time. The case-folded names are derived at Index load and are not serialized, as with Folder size (ADR-0010). `case:` switches to comparing NFC-only text.
- **Transform pinning per Index:** the Index header records the Transform ID it was built with, and Query terms are transformed with that ID, not with the current config. A config change takes effect only after the next Update, which in v1 is always a full rescan (ADR-0009).
- **Ranked order:** class = exact (whole folded name equals the term) < prefix < substring, then by Published path. With several name terms, the class of the best-ranked term decides. Globs and regex Hits rank as substring. Column sorts are stable, with Published path as the final tie-breaker.
- **Hit shape** (the public view every client renders): Database, Published path, name, type, flags, size (files) or Folder size and Entry count (directories, per the Folder size spec), mtime, btime (optional), match ranges in name and path, matched-via-Folded-name flag with the Folded name, and the Ranked-order class.
- **Index version:** an opaque identifier written by each Update (e.g. a monotonic counter plus a content hash). Later features (Exports, Chunk lists, SSE "Index updated") key on it.
- **Incremental-ready format:** the builder consumes a stream of Entries and the format keeps parent references positional, so a future change-journal backend can produce change sets without a format change (ADR-0009). No change-set API is built in this spec.
- **Locking:** an Update takes an exclusive lock per Database (lock file next to the Index). A second Update fails fast unless `--wait` is given. Search never takes the lock.
- **Error policy:** per-path scan errors are counted and reported, not fatal. A missing Root, an unreadable top-level Root, or a failed write aborts that Database's Update and leaves the previous Index version in place. The CLI's exit status reflects any failed Database.
- **CLI:** `locate64 update [db…] [--wait] [--config]` and `locate64 search <query> [flags]`. Convenience flags are translated into Query text and appended (ANDed) to the given Query, so the CLI has no matching logic of its own. Output formats: plain (default), `-0`, `--columns`, `--json`, `--ndjson`. Exit codes 0 / 1 / 2 as in story 67.
- **Storage locations:** config in the platform config directory, Index files in the platform data directory (one file per Database plus lock and temp files), both overridable.
- **WASM build:** `locate64-core`'s Index reader, Query parser, search engine and Transform must compile to wasm32. Scanner, file locking and mmap are native-only and feature-gated.

## Testing Decisions

- **One seam: the `locate64-core` public API**, entered two ways:
  - **(a) fixture tree → Index:** tests build an Index from an in-memory tree of Entries (the pattern set by issue 00, the core walking skeleton), load it, run a Query string and assert on Hits. This covers the Query language, text matching, Transforms, Ranked order, sorting and the Hit shape.
  - **(b) real temp directory → Update → Index:** tests create a directory tree in a temp dir (files, nested dirs, symlinks including loops, hidden files, excluded paths, an unreadable subdirectory where the OS allows it), run an Update from a Database definition through the public API, then Query it. This covers the scanner, exclusions, symlink handling, error reporting, atomic swap, Transform pinning and Index versions.
- **Thin CLI end-to-end tests:** a handful of tests run the `locate64` binary against a temp config and temp tree to check `update` and `search` wiring, flag-to-Query translation, each output format (including `-0` with names containing newlines), and exit codes. They don't re-test matching semantics.
- **A good test** checks external behaviour only: config/tree in, Hits (or CLI output) out. It does not inspect column layouts, the name-blob encoding, the walker's threading or the on-disk format bytes.
- **Cases to cover through the seam:**
  - every grammar construct: bare substring, globs as whole-name match, path terms, AND, `-term`, `OR`, parentheses, quoting, and every modifier with its value forms (sizes with units and ranges, absolute and relative dates, regex, `case:`, `fold:off`, `db:`);
  - parse errors with positions for unbalanced parentheses, bad sizes, bad dates and invalid regex;
  - NFC vs NFD names and case folding (including non-ASCII); `case:` exactness;
  - Transform: accent-folded and transliterated matches, the Folded-name flag on Hits, `fold:off`, and searches after a config change still using the Index's recorded Transform until the next Update;
  - Ranked order (exact < prefix < substring, path tie-break) and stable column sorts in both directions;
  - `created:` on Entries without birth time;
  - multi-Database search and `db:` restriction;
  - scanner: symlinks recorded and not followed (including a symlink loop), one-filesystem default, exclusions, unreadable paths counted while the Update succeeds, missing Root keeping the previous Index version;
  - atomic swap: a reader opened before an Update still sees the old Index version afterwards; a new reader sees the new one; Index versions differ;
  - concurrent Update refused without `--wait`.
- **Performance:** benchmarks (not pass/fail tests) for search over 10M synthetic Entries, natively multi-threaded (target < 100 ms) and in WASM single-threaded (target 100–300 ms), and for Update throughput on a large synthetic tree.
- **Prior art:** issue 00 (core walking skeleton) establishes fixture tree → Index → Query → Hits; the search-window spec builds its model tests on the same Hits. The repo has no code yet.

## Out of Scope

- Server, Users, Access rules, Rule sets, Exports, Chunks and sync, Streaming mode and the HTTP API (`locate64 serve`, `locate64 remote …`).
- Folder size and Entry count derivation (Folder size spec); this spec only provides the Index-load hook and the Hit fields.
- The search window, GUI and web app.
- Scheduling Updates (the Server scheduler and the installer's OS-timer registration).
- Change-journal or watcher based incremental Updates (after v1, ADR-0009).
- An optional trigram index (ADR-0003).
- Remap rules (client-side, search-window spec).
- History and Saved searches.
- Sharding for 100M+ Entries (stretch goal).
- Content search of any kind.

## Further Notes

- **Open risk carried over:** ICU4X transliteration is experimental (design.md §8). Accent folding should ship first; the transliteration preset ships only after `Any-Latin`-style coverage and WASM data size are verified. Until then the preset can be compiled out without changing the `Transform` trait.
- **Core walking skeleton (issue 00):** it builds the first minimal Index (stable path order, positional parents) and minimal Query (bare term + `type:`); Folder size issue 01 adds Folder size on top of it. The later issues from this spec should extend that skeleton rather than replace it, and should keep its test helpers.
- The Query parser's public AST with term positions is load-bearing for the search window's chip sync and narrowing checks. Design it for that use from the start rather than as an internal detail.
- WASM SIMD support varies by browser (design.md §8). Benchmark the wasm32 build early, even before the web app exists.
