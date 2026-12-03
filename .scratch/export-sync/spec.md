# Spec: Exports, Chunks and sync

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §3, §5 ("Export and sync") and §6 ("Common", "Web app"), and ADR-0001, ADR-0004, ADR-0007, ADR-0010. Builds on the local indexing and search core (`.scratch/local-index-core/`), core Rule-set filtering (`.scratch/folder-size/issues/04`) and the Server (`.scratch/server/`), which explicitly deferred Exports, Chunks and client sync to this spec. The search window (`.scratch/search-window/`, issues 09 and 15) consumes the Export size, sync commands and Synced-index Sources defined here.

## Problem Statement

I can search a Server's Databases over the network, but every keystroke is a round trip, and when I'm on a train, or the NAS is asleep, or the home server is being rebooted, I can't search at all. On my laptop I want the same instant, as-you-type search I get on local Databases, against the Server's Databases, and I want it to keep working when the Server is unreachable, with a clear "last synced" so I know how fresh it is. In the browser I'd like the same, but only when I choose to download, knowing in advance how big it is, and never over my phone's metered connection behind my back. Keeping a copy up to date must not mean re-downloading hundreds of megabytes after every nightly Update when only a few folders changed. And a restricted family member must never receive, in any downloaded byte, an Entry, folder name or total from outside what they're allowed to see.

## Solution

The Server builds, for every Index version and every distinct Rule set, an **Export**: the Index with everything that Rule set hides filtered out, serialized in stable path order. Each Export is cut into **Chunks** of about 64 KiB at content-defined boundaries, compressed and addressed by hash. A **Chunk list** says which Chunks make up an Export. Folded names are a separate Chunk stream. Folder size is never part of an Export; clients derive it on load from what they received.

Clients (`locate64 remote sync`, the GUI, and the web app's Web Worker) run one core sync engine. It fetches the Chunk list, fetches only the Chunks missing from its local Chunk store, verifies them, assembles a **Synced index** and swaps it in atomically. A Synced index is a Source like any other: searchable as you type, available offline, with "last synced" shown. Native clients keep their Chunk store in the cache directory; the browser keeps it in OPFS. The web app only syncs when the user turns on "search locally" for a Database, after seeing the Export size, and never automatically on a metered connection.

## User Stories

### Getting a Synced index

1. As a laptop user, I want to keep a Synced index of a Server's Database, so that I can search it as fast as a local Database.
2. As a laptop user, I want my Synced index to stay searchable while the Server is unreachable, so that I can find files offline.
3. As a laptop user, I want "last synced" shown for every Synced index, so that I know how fresh the results are.
4. As a CLI user, I want `locate64 remote sync [db…]`, so that I can sync from scripts and timers.
5. As a CLI user, I want `locate64 remote sync` with no arguments to sync every Database I have marked for syncing, so that one command keeps everything fresh.
6. As a CLI user, I want `locate64 search` to include my Synced indexes as Sources, so that one search covers local Databases and synced Server Databases.
7. As a CLI user, I want `source:` and `db:` to select Synced indexes the same way they select other Sources, so that I can restrict a search.
8. As a CLI user, I want `remote sync` to print how many Chunks and bytes it fetched and how many it reused, so that I can see that delta sync works.
9. As a CLI user, I want `remote sync` to exit non-zero if any Database failed to sync, so that scripts notice.
10. As a GUI user, I want a Synced index to update automatically when the Server announces a new Index version, so that I don't have to sync by hand.
11. As a GUI user, I want a Synced index to update when the GUI starts and the Server is reachable, so that it catches up after time offline.
12. As a GUI user, I want sync progress shown on the Database's row in the sidebar, so that I know a sync is running.
13. As a GUI user, I want searches to keep using the previous Synced index until the new one is complete, so that a sync never interrupts what I'm doing.

### Delta sync

14. As a user, I want a sync after a small change on the Server to fetch only a few Chunks, so that daily syncs are cheap.
15. As a user, I want a rename deep in a tree to change only the Chunks near it, so that renaming one folder does not re-download the whole Export.
16. As a user, I want an interrupted sync to resume without re-fetching the Chunks it already has, so that a flaky connection still makes progress.
17. As a user, I want Chunks fetched in parallel with a bounded number of requests, so that sync is fast without overloading the Server.
18. As a user, I want a Chunk whose content does not match its hash to be rejected and fetched again, so that a corrupted download never becomes a broken Synced index.
19. As a user, I want a failed sync to leave my previous Synced index in place, so that I'm never left with nothing.
20. As a user, I want Chunks that no Synced index uses any more to be removed from my Chunk store, so that the cache doesn't grow forever.
21. As a user whose Synced indexes share Chunks (e.g. two Databases with overlapping content, or two Index versions), I want each Chunk stored once, so that disk space is not wasted.

### Folded names

22. As a user of a Database with a Transform, I want my Synced index to match accent-folded and transliterated names like Server search does, so that Local search and Server search agree.
23. As a user on a slow link or a small device, I want to skip the Folded-name stream for a Database, so that I download less.
24. As a user who skipped Folded names, I want Local search on that Synced index to behave as `fold:off` and the window to tell me why, so that missing matches are not a mystery.
25. As a user, I want a Database without a Transform to have no Folded-name stream at all, so that nothing extra is offered or downloaded.

### Folder size and Synced indexes

26. As a user, I want Folder size in a Synced index computed from what I received, so that totals match what Server search shows me.
27. As a restricted user, I want Folder size in my Synced index to count only Entries I may see, so that totals don't hint at hidden content.

### Web: search locally

28. As a web user, I want to see the Export size of a Database before I turn on "search locally", so that I can decide whether the download is worth it.
29. As a web user, I want to see how much of that is already in my browser (on a re-enable), so that I know the real cost.
30. As a web user, I want "search locally" to download into browser storage (OPFS) and then search in a Web Worker, so that the page stays responsive.
31. As a web user, I want "search locally" to never start a download automatically on a metered connection, so that I don't burn mobile data.
32. As a web user on a metered connection, I want to be able to start a sync by hand after a warning, so that I'm in control.
33. As a web user, I want a locally searched Database to update automatically when the Server announces a new Index version, unless I'm on a metered connection, so that it stays current.
34. As a web user, I want to turn "search locally" off and have its Chunks deleted, so that I can reclaim space.
35. As a web user, I want to be told when the browser refuses or evicts storage, so that I understand why "search locally" stopped working.
36. As a web user on a shared computer, I want signing out to delete my Synced indexes from the browser, so that the next person can't read them.

### Access and security

37. As an Admin, I want each restricted User to receive only an Export filtered by their Rule set, so that Local search can't reveal hidden Entries.
38. As an Admin, I want Users with identical Rule sets to share one Export and its Chunks, so that the Server doesn't build and store duplicates.
39. As an Admin, I want a Chunk to be served only to Users whose current Rule set's Exports contain it, so that guessing a hash never reveals another Rule set's data.
40. As a restricted user, I want no name, ancestor directory or size from outside my Rule set to appear in any byte I download, so that the restriction is real.
41. As an Admin, I want an Access-rule change to take effect for sync on the next Chunk-list request, so that tightening a rule stops new data flowing immediately.
42. As a User whose access to a Database is withdrawn, I want my client to delete that Synced index on the next sync attempt, so that I don't keep data I'm no longer allowed to see.
43. As a User whose Rule set narrows, I want the next sync to replace my Synced index with the narrower Export and drop the Chunks no longer referenced, so that previously visible data does not linger.
44. As an Admin, I want sync requests authenticated the same way as search (session cookie or API token), so that there is one access model.

### Server side

45. As an Admin, I want Exports built lazily on first request for an (Index version, Rule set) pair, so that unused Rule sets cost nothing.
46. As an Admin, I want Exports and their Chunks cached and evicted LRU under a configurable cap, so that many distinct Rule sets can't fill the disk (design.md §8).
47. As an Admin, I want Chunks unused by the last N Index versions of every Database garbage-collected, so that the Chunk store stays bounded.
48. As an Admin, I want Chunks served as immutable, cacheable resources, so that browsers and proxies can cache them.
49. As an Admin, I want Export cache size, Chunk store size, Exports built and Chunks served visible in the metrics endpoint and logs, so that I can watch growth.
50. As an Admin, I want a client asking for an Index version that has been garbage-collected to be told to fetch the current Chunk list, so that old clients recover by themselves.
51. As a client author, I want the Chunk list to state the Export format version, so that a client can refuse an incompatible Export with a clear error rather than misread it.

### Configuration

52. As a native user, I want to mark Server Databases for syncing in my client config, so that the CLI and GUI agree on what to keep.
53. As a native user, I want per-Database options "include Folded names" and "sync automatically", so that I can tune bandwidth.
54. As a native user, I want Synced indexes stored under the platform cache directory, keyed by Server and User, so that two accounts or two Servers never mix.
55. As a native user, I want to delete a Synced index from the CLI (`locate64 remote sync --forget db`), so that I can clean up.

## Implementation Decisions

- **Modules in `locate64-core`** (deep modules, names indicative; all compile to wasm32 except where noted):
  - **Export writer:** given a loaded Index version and a Rule set, produces the Export as two byte streams in stable path order: the main stream (Entries with positional parent references, sizes, timestamps, type, flags, name blob) and, when the Database has a Transform, the Folded-name stream. It reuses the existing Rule-set filtered view (`.scratch/folder-size/issues/04`), so Server search and Local search see exactly the same Entries. Folder size and Entry counts are never written (ADR-0010). The header carries the Export format version, Index version, Transform ID and Entry count.
  - **Chunker:** content-defined chunking over a byte stream with a gear/FastCDC-style rolling hash, target ~64 KiB, with fixed minimum and maximum Chunk sizes, so boundaries are deterministic across platforms and runs. Each Chunk is addressed by the BLAKE3 hash of its **uncompressed** bytes (so compression level changes never change addresses) and stored zstd-compressed.
  - **Chunk list:** the ordered list of `(hash, uncompressed length, compressed length)` per stream, plus the Export header fields and totals (Export size = sum of compressed lengths per stream). It is the unit a client syncs to.
  - **Chunk store trait:** `has / get / put / delete / list` over hashes, with three implementations: directory (native, platform cache dir), OPFS (web, via `locate64-wasm` using synchronous access handles inside the Worker), and in-memory (tests). Writes are atomic per Chunk.
  - **Sync engine:** given a Chunk-list source and a Chunk fetcher (both traits; the HTTP implementations live in the client crates), a Chunk store and a Synced-index slot: fetch the Chunk list → compute the missing hashes → fetch them with bounded concurrency → verify each hash → `put` → assemble the streams → load through the existing Index reader (which derives Folder size) → swap the Synced index atomically → record "last synced" and the Index version → garbage-collect Chunks no Synced index references. Progress is reported as events (Chunks/bytes needed, fetched, reused). It is resumable because fetched Chunks persist before assembly.
  - **Synced-index Source:** a loaded Synced index is exposed to search exactly like a local Database Index, so the search engine, Ranked order, sorting and Hit shape need no changes. Its Source identity is (Server, Database).
- **Server (`locate64-server`) additions:**
  - **Export service:** on a Chunk-list request, resolve the caller's Rule-set identity (existing Access module), look up `(Index version, Rule-set identity)` in the Export cache, and build it on miss (single-flight: concurrent requests for the same pair wait on one build). The cache is LRU with a configurable byte cap; Chunks shared between Exports are stored once and reference-counted.
  - **Chunk authorization:** the Server keeps, per Rule-set identity, the set of hashes in its retained Chunk lists. A Chunk request is served only if the hash is in a retained Chunk list the caller's Rule set may see; otherwise 404 (not 403, so existence is not confirmed).
  - **Garbage collection:** after each Update, Chunks not referenced by any Chunk list of the last N Index versions (default 3, configurable) of any Database are deleted. Chunk lists for removed versions answer with a distinct "version gone" error that tells the client to re-request the current list.
  - **Metrics:** Export cache bytes and entries, builds, evictions, Chunk store bytes, Chunks served, added to the existing Admin metrics endpoint and logs (server issue 15).
- **API** (indicative, under the base path and `/api/v1`, same auth as search):
  - `GET databases/{db}/export` → the current Chunk list for the caller's Rule set (both streams, Export sizes, format version, Index version, Transform ID). `ETag` is the Index version plus Rule-set identity, so a client can poll with `If-None-Match` and get 304.
  - `GET chunks/{hash}` → zstd bytes, `Content-Type: application/octet-stream`, `Cache-Control: private, max-age=31536000, immutable`, `ETag` = hash.
  - The Databases list gains each Database's Export size for the caller and whether a Folded-name stream exists, which the search window's "search locally" toggle shows (search-window issue 15).
  - The existing SSE "Index updated" event is the trigger for automatic sync. No new event type.
  - Access withdrawn → `GET …/export` answers 403/404; the sync engine treats that as "delete this Synced index".
- **Folded-name stream** is fetched by default when present. When skipped, the Synced index is loaded without the Folded-name column and the search engine treats Queries on it as `fold:off`. The search-window model receives a "Folded names not synced" flag for that Source and shows it as a hint. Skipping also means the client never needs the Transform at query time for that Source, which keeps the ICU transliteration data out of the browser when the user opts out (design.md §8 WASM data size risk).
- **Client storage layout (native):** under the platform cache directory, one Chunk store per Server identity (base URL + certificate fingerprint) shared by that Server's Databases, and per (User, Database) a small state file: Index version, last synced, include-Folded-names flag, Chunk list. Synced indexes are loaded from assembled files next to the Chunk store so they can be memory-mapped.
- **Client storage layout (web):** OPFS directories keyed by Server origin and User id. Signing out deletes that User's directories. Storage persistence is requested (`navigator.storage.persist()`); failure or eviction surfaces as a Source-health warning.
- **Triggers:**
  - CLI: only on `locate64 remote sync`. Synced Databases are listed in the client TOML config under each Server; `--forget` removes one and its unreferenced Chunks.
  - GUI: at start-up when reachable, on SSE "Index updated" for a synced Database, and on demand from the sidebar ⋯ menu. One sync per Database at a time.
  - Web: only after the user enables "search locally" for that Database; then on SSE "Index updated", unless the connection is metered (`navigator.connection.saveData` or a 2g/3g effective type), in which case a "sync available" hint is shown and the user can start it by hand.
- **Atomicity:** a new Synced index is assembled into a temporary location and swapped in only after it loads successfully. Readers holding the previous version keep it until they finish, as with local Updates.
- **Format compatibility:** the Export format version is independent of the on-disk local Index format version. A client that does not support the Server's Export format version refuses to sync that Database with a structured error (Fluent message id) and keeps its previous Synced index.
- **WASM:** `locate64-wasm` exposes the sync engine, the OPFS Chunk store and search over Synced indexes to a Web Worker. The search-window model's "sync" and "local search" commands are executed there.

## Testing Decisions

- **Two seams, both already established:**
  - **(a) Core public API, extending fixture tree → Index.** Tests build an Index from a fixture tree, write the Export for a Rule set, chunk it into an in-memory Chunk store, run the sync engine against an in-memory Chunk-list source, load the resulting Synced index and run Queries. Assertions are on Hits, Folder size, Chunk counts and bytes fetched/reused.
  - **(b) `/api/v1` over real HTTP (server seam).** Tests start the Server in-process with a temp data directory, seed Users, Access rules and fixture Databases, and run the same core sync engine with its real HTTP fetcher and an in-memory Chunk store. The OPFS store is not exercised in Rust tests; it implements the same trait and gets a small browser smoke test in the web build.
- **A good test** checks external behaviour: tree + rules in; Hits, Folder sizes, request counts and HTTP responses out. It does not assert on chunk boundary positions, the rolling-hash parameters or the serialized byte layout, except for one property: a hidden name never appears in any Chunk's decompressed bytes.
- **Cases to cover:**
  - round trip: Synced index Hits equal Server search Hits for the same Query, User and Index version (Ranked order and column sorts);
  - Folder size and Entry counts on the Synced index equal the filtered view's, and differ correctly between a restricted User and the Admin;
  - delta: after adding one file, renaming one deep folder, or touching one mtime, a second sync fetches a small, bounded number of Chunks; an unchanged Index version fetches zero (304 on the Chunk list);
  - determinism: chunking the same Export twice, or on two Rule sets with identical rules, yields the same Chunk list;
  - restricted User: no hidden name, ancestor or Database appears in any Chunk; a Chunk hash from another Rule set's Export returns 404;
  - Rule-set narrowing, then sync: hidden Entries are gone and their Chunks are removed from the client store; access withdrawn: the Synced index is deleted;
  - Folded names: matches through Folded names on a Synced index; with the stream skipped, the Query behaves as `fold:off` and the Source carries the flag;
  - resilience: a corrupted Chunk is rejected and refetched; a sync interrupted halfway resumes and fetches only the rest; a failing Server leaves the previous Synced index searchable with its "last synced";
  - garbage collection: after N+1 Updates, Chunks only used by the oldest version are gone server-side, and a client pinned to it gets "version gone" and recovers;
  - Export cache: concurrent first requests build once; the byte cap evicts LRU;
  - CLI end-to-end (thin): `remote sync` output counts and exit codes; `search` includes the Synced index as a Source while the Server is stopped.
- **Performance:** benchmarks (not pass/fail) for Export build + chunking of 10M synthetic Entries, sync of a 1% change, and WASM assembly + load from an in-memory store.
- **Prior art:** core fixture tree → Index → Query → Hits (`.scratch/local-index-core/issues/00`, `.scratch/folder-size/issues/01` and `04`); in-process Server + HTTP client (`.scratch/server/issues/01`). The repo has no code yet.

## Out of Scope

- Server-side version-to-version patches or rsync-style diffs (ADR-0004 rejected them).
- Change-journal based incremental Updates (ADR-0009); sync works the same whatever produced the Index version.
- Syncing Folder size, thumbnails, previews or file content.
- Peer-to-peer or Server-to-Server replication.
- The "search locally" toggle's UI and the sidebar rendering (search-window spec); this spec provides the Export size, sync commands, progress events and flags they render.
- Configuring synced Databases through the Settings window (settings-window spec); this spec defines the config keys.
- Encrypting the client Chunk store at rest (it relies on OS user separation natively and on browser origin isolation on the web).

## Further Notes

- The BLAKE3 + zstd + gear-hash choices are decisions made here to close an open point in design.md ("addressed by hash"). The only externally visible constraints are: deterministic across platforms, identical in native and WASM, and hash over uncompressed bytes.
- design.md §8 lists Export-cache growth as an open risk; the LRU cap and metrics here are the mitigation. The default cap is 2 GiB, set from the 10M-Entry benchmark (ticket 11; `docs/benchmarks.md`, "Export and sync").
- Browser memory budget (measured, ticket 11): assembling a 10M-Entry Synced index takes about 390 B/Entry of wasm linear memory (415 with a Transform): 3.7 GiB plain and 3.95 GiB with a Transform of the 4 GiB limit, in headless Chromium 159 (renderer peak RSS 3.4-3.95 GiB). The limit is reached at about 11M Entries (10.3M with a Transform), extrapolated, not run. Other browsers and mobile were not measured; Node under WASI is not a browser.
