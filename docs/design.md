# locate64 — Design

Status: agreed in design session, 2026-11-18. Vocabulary follows [CONTEXT.md](../CONTEXT.md). Key trade-offs are recorded in [docs/adr/](adr/).

locate64 is a cross-platform successor to locate32: a file-name index that also records sizes and timestamps, searchable from a CLI, a native GUI and a web app — locally, against a Server, or against a Synced index of a Server's Database.

---

## 1. Scope

### Platforms

| Component | Windows | macOS | Linux x86-64 | Linux ARM64 | FreeBSD |
|---|---|---|---|---|---|
| CLI (`locate64`) | ✓ | ✓ | ✓ | ✓ | ✓ |
| Server (`locate64 serve`) | ✓ | ✓ | ✓ | ✓ | ✓ |
| GUI (`locate64-gui`) | ✓ | ✓ | ✓ | — | — |
| Web app | any modern browser (incl. mobile) |

No native mobile apps.

### v1 features

- Name search with wildcards and regex; path search.
- Filters: size, modified time, created (birth) time, file/directory, extension.
- Multiple Databases, each with Roots and exclusions.
- Scheduled Updates.
- Sortable results; Details / List / Thumbnail grid views and a Preview pane.
- Local history and Saved searches.
- Server with Users, Access rules, Server search, Streaming mode and chunked Index sync.
- Optional per-Database ICU Transform.

### Later / out of scope

- **After v1:** live content search ("grep the Hits"); change-journal / watcher based incremental Updates (NTFS USN/MFT, FSEvents, fanotify); Linux service menus (KDE, Thunar) and macOS Services in the context menu; optional trigram index for native clients.
- **Out of scope:** indexed full-text search; locate32 database import; Office document previews; native mobile apps.

---

## 2. Architecture

Everything is written in **Rust** around one core crate (ADR-0001).

```
crates/
  locate64-core     Index format, scanner, query parser/engine, Transforms,
                    Rule-set filtering, chunking/sync, Remap rules
  locate64-client   HTTP(S) client for a Server's API with certificate pinning (CLI and GUI)
  locate64-cli      `locate64` binary: update, search, serve, remote …
  locate64-server   HTTP API, auth, scheduler, thumbnails (linked into the CLI binary)
  locate64-gui      Slint desktop app (`locate64-gui`)
  locate64-wasm     core compiled to wasm32 for the web app's Web Worker
web/                Svelte web UI, embedded into the server binary
```

- **Binaries:** `locate64` (CLI and `serve`) and `locate64-gui`. Both can use local Databases, one or more Servers, or both at once.
- **Licence:** core crates are MIT OR Apache-2.0. The GUI uses Slint under its royalty-free licence (or GPLv3).
- **GUI toolkit:** Slint (ADR-0002). The web UI is a separate, thin Svelte app; logic lives in the core.

---

## 3. Index

### Entry fields

| Field | Notes |
|---|---|
| name | NFC-normalized; stored with original casing |
| parent | Reference to the parent directory Entry (tree; directory names are not repeated) |
| size | u64. Files only; a directory's total is the derived **Folder size** (below) |
| mtime | i64, ns precision where available |
| btime | Optional (birth time: Windows/macOS, `statx` on Linux where supported) |
| type | file / directory / symlink |
| flags | hidden, system, readonly, symlink |

Not stored: atime, owner, mode, inode numbers.

### Scanning

- Periodic full rescans using a parallel directory walker (ADR-0009). The format and engine still accept incremental change sets, so watcher/journal backends can be added later.
- Symlinks are recorded, never followed (no option changes this). By default each Root stays on one filesystem; a per-Database option can turn that off.
- Exclusions: gitignore-style patterns per Root, plus one Global exclusion list per config that every Root uses unless it opts out (ADR-0011). In `config.toml`: a top-level `exclude = [...]` is the global list; a Root's own `exclude` adds to it, and `global_exclude = false` on a Root ignores the global list.
- The Update writes the new Index version into a separate file and swaps it in atomically; running searches keep the previous version mapped.

### Layout

- Columns, memory-mappable, in **stable path order** (depth-first, sorted by name). Parent references are positions in that order, not volatile IDs, so a local change only moves nearby bytes. This is what makes chunked sync efficient (ADR-0004).
- Name blob: all names back to back, with an offset column. An optional **Folded-name** column exists when the Database has a Transform.
- **Folder size** is a derived column, never stored in an Export or synced (ADR-0010). It is one backwards pass over the size column in path order, each Entry adding its size to its parent: O(n), roughly 20–50 ms for 10M Entries natively. It is computed wherever an Index is loaded: after an Update, after a sync, and when the server builds each Rule set's Export, so totals only ever include Entries the Rule set can see. Native local Databases may cache it in a file next to the local Index file.
  - Counts apparent size (file length), not allocated blocks. Symlinks count as 0 and are never followed. Excluded subtrees and other filesystems are not indexed and so not counted. Hard links are counted once per link. The UI calls it "indexed size" in tooltips so it is not mistaken for `du`.
  - The same pass also yields a per-folder Entry count.
- Search is a **multi-threaded SIMD scan** of the name blob; there is no auxiliary index (ADR-0003). Target: 10M Entries in under 100 ms natively; roughly 100–300 ms single-threaded in WASM. 100M+ Entries is a stretch goal and may need sharding.

### Text matching

- Always on: Unicode case folding (unless `case:` is used) and NFC normalization, at Update time and at query time.
- Optional **Transform** per Database (ADR-0008): presets *accent folding* (Latin → ASCII) and *transliteration* (any script → Latin → ASCII; not yet available); custom transform IDs for power users, limited to the transforms compiled into the build.
- The Transform runs at Update time and fills the Folded-name column. Query terms get the same Transform. By default a term matches the original **or** the Folded name; `fold:off` turns this off for a Query. Query terms are transformed with the Transform recorded in the Index header, not the current config, so a config change takes effect only after the next Update. An Index whose recorded Transform is not compiled into this build still loads; its terms then match Folded names untransformed (case-folded only).
- A bare `case:` and `fold:off` are query-wide switches: they cannot be negated or used inside an `OR`.
- Only name terms (bare and glob, including `case:term`) match Folded names. `regex:`, `ext:`, `path:` and path terms (terms containing a separator) match original names and paths only.
- Hits: a Hit that matched only through its Folded name carries that flag and the Folded name. Highlight ranges always refer to the original name: a Folded-only match highlights nothing in the name, while other terms of the same Query that match the original name are still highlighted. Ranked order takes, per term, the better of its original-name and Folded-name class (a Folded-name match is not demoted).
- Changing a Database's Transform requires a full Update.

---

## 4. Query language

One grammar, parsed in the core and shared by every client. GUI and web filter widgets only edit the Query string. CLI flags are shorthand that get translated into it.

```
*.mkv size:>1G modified:2024 path:/srv/media -sample
```

- **Bare terms** match the name: substring by default; `*`/`?` wildcards turn the term into a whole-name glob. A term that contains a path separator matches the full path.
- Terms are **ANDed**. `-term` negates. `OR` and parentheses group alternatives.
- Modifiers (initial set): `path:`, `ext:`, `type:file|dir|link`, `size:` (see below), `modified:` / `created:` (dates, ranges, relative like `7d`), `regex:`, `case:`, `fold:off`, `db:`, `source:`.
- `size:` grammar: `N` (exact), `>N`, `<N`, `>=N`, `<=N`, or an inclusive range `A..B` (both ends required, `A <= B`). `N` is digits with an optional unit `K`, `M`, `G` or `T` (case-insensitive, binary multiples: `K` = 1024); a bare number is bytes. No other unit spellings (`GB`, `KiB`) and no decimals; a bad value is a parse error positioned at the offending bound. By default `size:` matches files only (never folders or symlinks). It matches folders by Folder size when a positive `type:dir` is among the operands of the same or an enclosing AND (a parenthesised group counts: `(type:dir foo) size:>1G`). The scope is inherited by everything nested in that AND, including `-size:` and `OR` groups; `OR` alternatives are scoped independently (`(type:dir size:>1G) OR size:>10M` is files-only on the right), and a negated `-type:dir` never scopes its siblings.
- `path:` takes a value starting with `/` (or a drive such as `C:/`) as a **subtree**: the directory itself and everything beneath it (a trailing `/` is ignored; whole path components are matched, so `path:/srv/media` matches neither `/srv/media-old` nor `/srv/medi`, and `path:/srv/med` does not match `/srv/media`). Any other value is a substring of the Published path. No wildcards; case-insensitive unless a bare `case:` is present.
- `ext:` takes one extension or a comma list (`ext:mkv,mp4`; a leading `.` is allowed), always case-insensitive. The extension is the text after the name's last `.`; a dotfile such as `.mkv` has none. It applies to every Entry type. An empty item is a parse error.
- `type:file|dir|link` selects the Entry type.
- `db:name` restricts to the Database of that name (exact match). It is evaluated per Database, so it composes with `-`, `OR` and parentheses. The parser accepts any name; checking it against the configured Databases is a separate step (`Databases::check`), which rejects an unknown name with an error positioned at the name (just inside the quote when quoted). A configured Database that has no usable Index still counts as known.
- `source:name` is accepted so that Queries written for multi-Source clients parse. `source:local` (any casing) has no effect. Any other value evaluates as false for every Entry (so `source:x` matches nothing and `-source:x` matches everything) and is reported as an unavailable-Source warning positioned at the value.
- A search over several Databases (`Databases::search`) merges every Database's Hits into one list in the requested order (Ranked order or a column sort, then Published path, then Database order) and applies the limit to the merged list. Each Hit names its Database. A Database that has never been updated, or whose Index cannot be read, is reported as a warning next to the Hits and never blocks the others.
- `modified:` / `created:` compare against the Entry's mtime / birth time. Times have one-second resolution. Calendar dates count days in the **Query time zone** (the searcher's IANA zone, see [ADR 0013](adr/0013-query-dates-in-the-searchers-time-zone.md)); relative ages and "now" have no zone. Values:
  - a date `YYYY`, `YYYY-MM` or `YYYY-MM-DD` (zero-padded, validated), meaning that whole year, month or day in the Query time zone (a range across a daylight-saving change still starts and ends at local midnight; a day whose midnight does not exist starts at the first instant that does); bare, it matches that period;
  - a relative age `N` followed by `h`, `d` or `w` (hours, days, weeks; no month or year units), measured back from "now";
  - an optional `>`, `>=`, `<`, `<=` in front; or a range `A..B` with both ends required.
  - On dates, `>2024-03` means after the end of March, `<2024-03` before its start, `>=` and `<=` include the period. In a range both ends are inclusive and cover whole periods, so `2024-03..2024-06` runs from 1 March 00:00:00 to 30 June 23:59:59 local time. Ends run oldest first (`14d..7d`), may mix dates and relative ages, and a start later than its end is a parse error when both ends are dates or both are relative; an inverted mixed range (e.g. `2030..7d`) is not rejected and simply matches nothing.
  - A relative value is an age: bare `7d` and `<=7d` mean "at most 7 days old", `<7d` younger than, `>7d` older than, `>=7d` at least that old. Future times count as age zero, so `7d` includes them.
  - Directories and links have an mtime, so `modified:` applies to every type. `created:` is false for an Entry with no birth time, which is therefore excluded (and included by `-created:...`).
  - The Query time zone is part of the search context too (`SearchContext::zone`, a `QueryZone`): parsing is zone-free, so one parsed Query serves searchers in different zones. Local search (GUI, CLI) uses the system zone, and UTC when it cannot be found. A Server search uses the zone named by the optional request field `"time_zone"` (see Server search API): the GUI and the CLI send the system zone's name, and the web host will send the browser's through the `time_zone` of `StartServerSearch` (the model takes it from `Platform::time_zone`).
  - "Now" is part of the search context (`SearchContext::now`), so tests and callers can fix it; `Index::search` (system clock, read once per search) exists only with the `native` feature, because `SystemTime::now` panics on wasm32; WASM callers use `search_with`.
- Case-insensitive by default.

---

## 5. Server

### Configuration and scheduling

- State lives in SQLite under the data directory: Users, Access rules, Databases, Roots, schedules, Saved searches.
- `locate64 serve --config seed.toml` seeds state declaratively. Every key also has a `LOCATE64_*` environment variable. The exception is `LOCATE64_UPDATE_POLL_MS`, an undocumented test-only hook of `locate64 update`.
- Desktop and standalone setups use a TOML config, which the GUI edits.
- The Server runs Updates with its own scheduler. On the desktop, the installer offers to register an OS timer (systemd user timer, Task Scheduler or launchd) that runs `locate64 update`.

### Users and access

- On first run, the server creates the **Admin**, who has full rights.
- Authentication:
  - built-in Users (argon2id passwords, session cookies for the web, API tokens for CLI/GUI);
  - optionally OIDC or a trusted auth header (e.g. Authelia or Authentik forward-auth). The header is honoured only from **trusted proxies**.
- **Access rules** apply per Database. Each grants a Permission (`metadata` or `content`) on a subtree, as **allow** or **deny**; deny wins. Access can also be granted or withheld for a whole Database.
- A User sees no ancestor directories outside their allowed subtrees.
- Every request is checked against the Rule set: search, Export, thumbnail, preview and download.

### Server search API

- Versioned JSON API under `/api/v1`. The CLI, GUI and web use the same API.
- Default mode: the server sorts all Hits and returns pages (1,000 per page) with a total count.
- **Streaming mode** (ADR-0005): if evaluating a Query takes longer than a threshold (configurable, default 1 s), the response switches to **NDJSON**:
  - a header line, then batches of Hits, then a trailer with totals;
  - the client sorts as Hits arrive;
  - cancelling means closing the request (AbortController; on HTTP/2 this resets only that stream); the Server stops scanning between scan chunks and frees the User's search slot;
  - the wire shape (header `{"type":"header","mode":"stream","sort","direction","index_versions"}`, batches `{"type":"hits","hits":[…]}` of at most 1,000 unsorted Hits, trailer `{"type":"trailer","total","capped","complete","warnings"}`) is documented in `crates/locate64-server/src/stream.rs`;
  - a request field `"stream": false` opts out and always gets JSON pages; a stream that ends without a trailer is incomplete;
  - a configurable per-User limit on concurrent searches (default 4) is refused with `429 too_many_searches`.
- An optional request field `"time_zone"` names the searcher's IANA time zone (`Asia/Tokyo`), in which calendar dates of `modified:` / `created:` count days (ADR 0013). It is UTC when absent, never the Server's own zone. An unknown name is `400 invalid_request`.
- **Web links** (ADR-0016, setup in `docs/deployment.md`): every Hit the Server returns (paged, Streaming mode) may carry an optional string field `web_link`, the address of the file on a web file server; it is absent when no link matches. A Hit may also carry an optional string field `web_folder_link`, the address of its folder (a file gives the folder it lies in, a folder gives itself, a symlink counts as a file; always ending in `/`); it is absent when `web_link` is, and for a file or symlink exactly at a link's prefix unless some rule covers its parent folder. Neither depends on the viewer's Permission. Three endpoints:
  - `GET /api/v1/web-links`: for a User `{"admin": [...], "own": [...]}`; for the Guest `{"admin": [...]}`, only the prefixes it can see. Each link is `{"prefix", "url"}`.
  - `PUT /api/v1/admin/web-links` (Admin): body `{"links": [...]}` replaces the Admin's list and returns `{"admin": [...]}`.
  - `PUT /api/v1/web-links/own` (any User, not the Guest): the same for the caller's own list, returning `{"own": [...]}`.
  - A bad list is `400 invalid_web_links` with `args.errors` of `{"field": "links[i].prefix"|"links[i].url", "problem": "invalid_prefix"|"invalid_url"|"duplicate_prefix"}`; nothing is stored.
- Hit cap: configurable, default 1M. Beyond it the response reports "1M+, refine your Query".
  - In Streaming mode a capped result holds the *first* `max_hits` Hits found, unsorted, not the best `max_hits` as in paged mode (the stream is unsorted, so nothing better is known); the trailer's `capped: true` and `complete: false` flag this.
- **Narrowing locally:** if the previous result was complete (not capped) and the new Query only narrows it, the client filters the Hits it already has without asking the server.
- Push events ("Index updated", Update progress) use **SSE**.
- Streaming responses send `X-Accel-Buffering: no`. The docs give proxy settings (e.g. Caddy `flush_interval -1`).

### Content access

- Requires the `content` Permission.
- **Thumbnails:** generated on the server and cached on disk with LRU eviction (default cap 1 GB). Images use pure-Rust decoders. Video frames use ffmpeg if it's present (detected at runtime).
- **Previews:** text/code (first N KB), PDF, archive listings, images, and audio/video via HTTP range requests.
- **Downloads:** with range support.
- Content is read via the Scan path. Published paths are translated back only on the server (ADR-0006).

### Export and sync

- For each Index version and each distinct Rule set, the server builds an **Export**: the Index with everything the Rule set hides filtered out. It is cached per Rule set, so Users with identical rules share it (ADR-0007).
- Each Export is serialized in stable path order and split into **Chunks** of about 64 KiB, using content-defined boundaries from a rolling hash (ADR-0004).
  - Chunks are zstd-compressed and addressed by hash.
  - They are served as immutable, cacheable resources.
  - The **Chunk list** for an Index version tells a client which Chunks to fetch; it fetches only the ones it doesn't have.
- Folded names form a **separate Chunk stream**, so clients can skip them.
- Chunks unused by the last N Index versions are garbage-collected.

---

## 6. Clients

### Common

- **Sources:** local Databases and any number of Servers. Hits from all of them are merged into one list with a Source column and a Source filter.
- **Synced indexes:** the client keeps the Chunk store in a cache directory (native) or OPFS (browser). Synced indexes stay searchable while the Server is unreachable, with "last synced" shown.
- **Remap rules** are an ordered list of prefix substitutions (first match wins), stored on the client.
  - A Server may offer suggested defaults.
  - Path separators are converted automatically when the target looks like a Windows path (`\\host\share`, `X:\`).
  - They apply to Published paths only.
- **History** is kept locally. **Saved searches** are stored locally and can optionally be stored in the User's Server account, which shares them across clients.
- **Views:** Details (sortable columns), List, Thumbnail grid (adjustable size) and a Preview pane, remembered per Database or Saved search.
- **Localization:** Fluent catalogs shared between GUI and web; English and German at launch.
- **Accessibility:** keyboard-first navigation everywhere. Screen-reader support is best effort, not a v1 requirement.

### Search window

Agreed in design session, 2026-11-19. The GUI and the web app share one layout; native-only and web-only parts are marked. Settings (Databases, Roots, Transforms, Servers, Remap rules, schedules) are a separate window, reached via ⚙ / Tools.

- **Style:** dense content in a modern shell — a compact table with filter chips, not a card layout. One search per window (no tabs in v1). Light/dark follows the OS, with an override.
- **Header (web only):** Server name, User menu (API tokens, account Saved searches, sign out), language picker. On native these items live in each Server's ⋯ menu in the sidebar.
- **Query field:**
  - Searches as you type (~150 ms debounce) for local Databases and Synced indexes; Server search runs on a typing pause or Enter.
  - Autocomplete for modifiers; History dropdown (↓ or Ctrl+H); ☆ saves the current search.
- **Filter chips:** Type, Size, Modified, Ext, plus "+ filter" for Created, Path, Regex, Case, Fold. Sync is two-way: a chip writes its modifier into the Query, and a typed modifier lights up its chip. A modifier a chip cannot represent (e.g. inside an `OR` group) shows the chip as "custom".
- **View switcher:** segmented Details | List | Thumbnails at the right of the toolbar (Ctrl+1/2/3); a size slider appears in Thumbnails view, and the tiles follow it while it is dragged. The Preview toggle and ⚙ follow as icon buttons and end the toolbar; on phones ⚙ is only in the Tools menu.
- **Sidebar** (collapsible, Ctrl+B):
  - Sources tree: each Server with its Databases. Every row has a checkbox, health and "last synced" state, Update progress and a ⋯ menu.
  - Web: a per-Database "search locally" toggle that shows the Export size before downloading and never syncs automatically on metered connections.
  - Saved searches below the Sources.
- **Results:**
  - Details columns: Name (with icon), Path, Size (Folder size for folders; sorting by Size mixes folders and files), Modified, Source (shown only when more than one Source is active). Optional: Created, Ext, Type, Flags. Path shows the remapped path when a Remap rule matches, with the Published path in a tooltip.
  - **Ranked order** by default; clicking a column header switches to a plain column sort.
  - In Streaming mode, Hits are inserted in sorted position, but the row in view or selected stays anchored; a "↑ N new above" pill jumps to the top.
  - Matched text is highlighted in Name and Path. A Hit that matched only through its Folded name gets a ≈ marker, with the Folded name in a tooltip.
- **Start panel** when there is no Query: recent History, Saved searches, a syntax cheat sheet and Source status.
- **Action bar** on selection, alongside the context menu: Open, Open folder, Copy path, Open with ▸ (native); Download, `locate64://` link (web). File actions are greyed out, with a tooltip, when no Remap rule reaches a local path; Copy path always works.
- **Preview pane:** right side; for a folder it shows "Folder · N Entries · Folder size"; toggled by Space or a toolbar button, resizable, remembered per Database or Saved search.
- **Status bar:** Hit count ("1M+ — refine your Query" when capped), time taken, selection count and total size (folders count with their Folder size); during Streaming mode, progress and Cancel (or Esc); Source-health warnings, e.g. "1 Source unreachable — showing Synced index from 2 h ago" (also shown as an icon in the sidebar).
- **Keyboard:** typing anywhere goes to the Query; ↓ moves into the results, Esc goes back (or cancels a Stream). In results: Enter opens, Ctrl+Enter opens the containing folder, Ctrl+C copies path(s), Space toggles Preview, Shift+F10 / Menu key opens the context menu. Ctrl+L focuses the Query, Ctrl+S saves the search. On macOS, Ctrl becomes Cmd.
- **Mobile web:** Query field, a sideways-scrolling chip row, and results as two-line rows (name + icon; path · size · date). No Details table on phones. Sources and Preview open as sheets; the Action bar sticks to the bottom.

### CLI

- `locate64 update [db…]`, `locate64 search <query>` (plus convenience flags), `locate64 serve`, and `locate64 remote …` (login, sync, search against a Server).
- Output formats: plain paths (`-0` for NUL-separated), columns, and JSON/NDJSON.

### GUI (Slint)

- **Actions:** open, open containing folder, copy path(s), drag out to other apps.
- **Context menu:** the app's own menu on every OS, including **Open with ▸** (the OS's registered handlers: `SHAssocEnumHandlers`, gio/`mimeapps.list`, `LSCopyApplicationURLsForURL`). On Windows, the full Explorer `IContextMenu` is also available: an "Explorer menu" item of the app's menu opens the native menu beside it (an item, not a nested cascade), and Shift+right-click shows it directly; it is disabled when the selection spans several folders. Linux service menus and macOS Services come after v1.
- **Remote Hits** are remapped. File actions are enabled only if the remapped path exists locally.
- **Icons:** the OS's file-type icons (`SHGetFileInfo`, `NSWorkspace`, freedesktop icon theme + MIME), with the bundled set as fallback.
- **Thumbnails:**
  - Hits from a Server with `content` Permission: always use the Server's thumbnails.
  - Local disks: OS thumbnail systems first (`IShellItemImageFactory`, QuickLook, freedesktop thumbnail cache and thumbnailers), with the built-in generator as fallback.
  - Network filesystems (detected via `statfs`, `GetDriveType`, `MNT_LOCAL`):
    - generate locally only for files ≤ 16 MB (configurable per mount), with concurrency of 2;
    - never call OS thumbnailers that may read whole files;
    - a "slow link" toggle turns local generation off.

### Web app (Svelte)

- Embedded in the server binary and served under an optional base path.
- Server search by default. A per-Database **"search locally"** toggle shows the Export size before downloading. It never downloads automatically on metered connections (`navigator.connection.saveData` / effective type).
- Local search runs `locate64-wasm` in a Web Worker against the OPFS Chunk store.
- **Open:** copy the remapped path, or use a `locate64://` link, a protocol the native GUI registers.
- Previews use the browser's own media players and pdf.js. The bundled icon set is always used.

---

## 7. Deployment

### Bare metal

- TLS is built in (rustls with the `aws-lc-rs` provider) and uses cert/key files.
- The key exchange is the hybrid post-quantum X25519MLKEM768 (TLS 1.3) whenever the other side supports it, else a classical one. Certificates and their signatures stay classical.
- If no certificate is configured, the server generates a **self-signed certificate** on first run and prints its fingerprint. Native clients pin it on first use.
- `--insecure-http` allows plain HTTP for LAN or proxy setups.
- No built-in ACME.

### Docker

- Multi-arch image (amd64, arm64) on GHCR: a static musl binary on a distroless base. A `-ffmpeg` tag adds video thumbnails.
- Image defaults:
  - `LOCATE64_TLS=off`
  - `LOCATE64_TRUSTED_PROXIES=172.16.0.0/12`
  - `LOCATE64_BASE_PATH` for hosting under a subpath (unset = root)
- Volumes:
  - `/config` for SQLite, the Chunk store and the thumbnail cache;
  - Roots mounted read-only under `/data/...`, with the Published path set to the host or NAS path.
- `PUID`/`PGID`, a `/healthz` endpoint and a Docker `HEALTHCHECK`.
- Example `compose.yaml` files:
  - **Traefik:** labels, plus an optional forward-auth middleware;
  - **Caddy:** `reverse_proxy` + `flush_interval -1`.

### Releases

- GitHub releases (static binaries for every target), Homebrew and Scoop.
- Other channels are left to the community.

---

## 8. Open risks

- **ICU4X transliteration is experimental.** As of 2026-11-18 it lives in `icu_experimental` 0.7.0 (`icu_experimental::transliterate::Transliterator`), and its API is explicitly unstable. Transforms are selected by BCP-47 T-extension locale, e.g. `und-t-und-latn-d0-ascii`, rather than legacy IDs like `Latin-ASCII`. Coverage of `Any-Latin`-style transliteration and the WASM data size are **not yet verified**. Mitigation: hide it behind a `Transform` trait in the core, pin the crate version, and verify both before committing to the transliteration preset (ADR-0008).
- **WASM scan speed** on 10M Entries depends on the browser's SIMD support. Benchmark early.
- **The Export cache can grow** with many distinct Rule sets. Monitor it and cap it with LRU eviction. The default cap is 2 GiB of stored Chunk bytes (`LOCATE64_EXPORT_CACHE_BYTES`): one Rule set's Export of a 10M-Entry Database is about 241-249 MB stored (24 MB at 1M), so three retained versions count about 0.75 GB; building one takes about 8 s and 1 GB over the Index (`docs/benchmarks.md`, "Export and sync"). A change spread evenly over the path order makes every Chunk new (full re-download).
