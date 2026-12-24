# locate64 — Design

Architecture and domain design. See [CONTEXT.md](../CONTEXT.md) for vocabulary,
[ADRs](adr/) for decisions, and the [configuration reference](environment.md)
for supported settings.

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
- The paths a succeeded Update could not read are stored beside the Index as its **Error list** (ADR-0020).

### Layout

- Columns, memory-mappable, in **stable path order** (depth-first, sorted by name). Parent references are positions in that order, not volatile IDs, so a local change only moves nearby bytes. This is what makes chunked sync efficient (ADR-0004).
- Name blob: all names back to back, with an offset column. An optional **Folded-name** column exists when the Database has a Transform.
- **Folder size** is derived on load with a backwards O(n) pass over Entries. It includes only visible indexed Entries, counts apparent file length, counts hard links independently, and skips symlink contents. The same pass computes each folder's Entry count. Native local Indexes may cache the totals alongside the Index; Exports omit them (ADR-0010).
- Search is a **multi-threaded SIMD scan** of the name blob; there is no auxiliary index (ADR-0003). Target: 10M Entries in under 100 ms natively; roughly 100–300 ms single-threaded in WASM. 100M+ Entries is a stretch goal and may need sharding.

### Text matching

- Always on: Unicode case folding (unless `case:` is used) and NFC normalization, at Update time and at query time.
- Optional **Transform** per Database (ADR-0008): presets *accent folding* (Latin → ASCII) and *transliteration* (any script → Latin → ASCII; not yet available); custom transform IDs for power users, limited to the transforms compiled into the build.
- The Transform runs at Update time and fills the Folded-name column. Query terms get the same Transform. By default a term matches the original **or** the Folded name; `fold:off` turns this off for a Query. Query terms are transformed with the Transform recorded in the Index header, not the current config, so a config change takes effect only after the next Update. An Index whose recorded Transform is not compiled into this build still loads; its terms then match Folded names untransformed (case-folded only).
- A bare `case:` and `fold:off` are query-wide switches: they cannot be negated or used inside an `OR`.
- Only name terms (bare and glob, including `case:term`) match Folded names. `regex:`, `ext:`, `path:` and path terms (terms containing a separator) match original names and paths only.
- Hits: a Hit that matched only through its Folded name carries that flag and the Folded name. Highlight ranges always refer to the original name: a Folded-only match highlights nothing in the name, while other terms of the same Query that match the original name are still highlighted. Ranked order takes, per term, the better of its original-name and Folded-name class (a Folded-name match is not demoted).
- Changing a Database's Transform requires a full Update.

## 4. Query language

One grammar, parsed in the core and shared by every client. GUI and web filter widgets only edit the Query string. CLI flags are shorthand that get translated into it.

```
*.mkv size:>1G modified:2024 path:/srv/media -sample
```

- **Bare terms** match the name: substring by default; `*`/`?` wildcards turn the term into a whole-name glob. A term that contains a path separator matches the full path.
- Terms are **ANDed**. `-term` negates. `OR` and parentheses group alternatives.
- `regex:^IMG_\d+` matches a regular expression on names (or full paths when the expression contains `/`). `case:term` forces a case-sensitive term; bare `case:` applies query-wide. `fold:off` disables Folded-name matching for that Query.
- `size:` accepts `N`, `>N`, `<N`, `>=N`, `<=N`, or `A..B` (inclusive, both bounds required). `N` is an integer byte count with an optional binary suffix `K`, `M`, `G` or `T`. With a positive `type:dir` in the same or enclosing AND, size uses Folder size; otherwise it matches files. AND scopes propagate to nested operands, OR branches have independent scope, and `-type:dir` does not set scope.
- `path:` matches whole Published path components when absolute (including Windows drives); otherwise it is a case-insensitive substring. Trailing slashes are ignored; wildcards are unsupported. Bare `case:` makes path comparison case-sensitive.
- `ext:mkv,mp4` matches extensions case-insensitively (leading dot optional); dotfiles alone have no extension. Empty list items are invalid.
- `type:file|dir|link` selects Entry type. `db:name` restricts the exact Database name. Unknown Databases produce a query error. `source:local` is unrestricted in the core; unavailable Sources produce a warning and match nothing.
- Multi-Database searches merge Hits in the requested order, then by Published path and Database order, applying the limit to that merged list. Missing or unreadable Indexes produce warnings.
- `modified:` and `created:` compare mtime or birth time (second resolution). Values can be calendar periods (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`), ages (`7h`, `7d`, `7w`), comparisons, or inclusive ranges with both bounds. Dates use the Query time zone (default UTC on the Server). For dates, `>2024-03` means after March, `>=` includes it, and ranges include entire end periods. For ages, `7d` and `<=7d` mean at most seven days old, `>` means older; future times count as age zero. Ranges run oldest first (`14d..7d`), may mix dates and ages, and inverted mixed ranges match nothing. Directory and link mtime can match; missing birth times never match `created:` unless negated.
- Local clients use the system zone (UTC fallback); remote clients send `time_zone` from the searcher's system or browser (ADR 0013). WASM supplies both time zone and “now” through `SearchContext`.
- Case-insensitive by default.

## 5. Server

### Configuration and scheduling

- State lives in SQLite under the data directory: Users, Access rules, Databases, Roots, schedules, Saved searches.
- `locate64 serve --config seed.toml` seeds state declaratively. Most settings also have `LOCATE64_*` variables; the [configuration reference](environment.md) lists all options and seed-only fields.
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
- **Web links** (ADR-0016): Hits may include `web_link` and `web_folder_link` (the containing folder, or the folder itself, with a trailing slash). They are independent of metadata/content Permission. Admins manage the shared list via `PUT /api/v1/admin/web-links`, Users manage their own via `PUT /api/v1/web-links/own`; `GET /api/v1/web-links` returns visible rules. Each link has `prefix` and `url`. Invalid lists return `400 invalid_web_links`. See [configuration](deployment.md#web-links).
- **Error list** (ADR-0020): `GET /api/v1/admin/databases/{name}/errors` (Admin only) returns the stored file as `application/zstd`, with its Index version in `X-Locate64-Index-Version`; without a readable list it is `404 no_error_list`. The Update history marks the matching record with `"error_list": true`.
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

Native and web clients share the search/Settings model, with the following views:

- Query field searches while typing (~150 ms debounce locally); Enter starts remote search. Modifier autocomplete, History (Down/Ctrl+H), and Saved searches (star/Ctrl+S).
- Filter chips synchronize with the Query (Type, Size, Modified, Ext; additional Created, Path, Regex, Case and Fold). "Custom" represents a modifier too complex for its chip.
- Details, List and adjustable Thumbnails (Ctrl+1/2/3). The sidebar (Ctrl+B) contains Sources, health, Update controls and Saved searches; the web offers per-Database local sync.
- Details columns include Name, Path, Size, Modified, Source and optional Created, Ext, Type, Flags. Ranked order is default; column clicks choose a plain sort. Match ranges are highlighted; Folded-only matches show an ≈ marker.
- Streaming preserves the viewed or selected row position; the status bar reports Hits, elapsed time, selection, progress and Source warnings.
- Preview (Space) shows content or folder totals. Actions include Open, Open folder, Copy path, Open with, Download and `locate64://` links when supported. Local actions require a reachable remapped path.
- Ctrl+L focuses Query; Down enters results; Escape returns or cancels an active search; Enter opens, Ctrl+Enter opens the folder, Ctrl+C copies paths. Shift+F10 opens the context menu. macOS uses Cmd. Mobile web uses two-line rows and Sources/Preview sheets.

### CLI

- `locate64 update [db…]`, `locate64 search <query>` (plus convenience flags), `locate64 errors <database>` (the last Update's Error list, `path: message` lines), `locate64 serve`, and `locate64 remote …` (login, sync, search against a Server).
- Output formats: plain paths (`-0` for NUL-separated), columns, and JSON/NDJSON.

### GUI (Slint)

- **Error list:** **Show all…** under the last Update's errors in Settings (local and Server Databases, and the Update history) opens one window per Database.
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
- For an Admin, **Show all…** in the Update history opens the Error list in a dialog; `locate64-wasm` decodes and groups it.
- Previews use the browser's own media players and pdf.js. The bundled icon set is always used.

## 7. Deployment

See [deployment.md](deployment.md) for native Services, Docker, proxy,
authentication and release steps. All environment and TOML settings are in
[environment.md](environment.md).

Native HTTPS uses rustls/aws-lc-rs, with hybrid X25519MLKEM768 when supported.
The Server generates a localhost certificate on first start unless a custom
certificate is configured. TLS termination and ACME can be handled by a proxy.
Docker provides amd64/arm64 distroless images and the FFmpeg variant.

## 8. Open risks

- **ICU4X transliteration is experimental.** As of 2026-11-18 it lives in `icu_experimental` 0.7.0 (`icu_experimental::transliterate::Transliterator`), and its API is explicitly unstable. Transforms are selected by BCP-47 T-extension locale, e.g. `und-t-und-latn-d0-ascii`, rather than legacy IDs like `Latin-ASCII`. Coverage of `Any-Latin`-style transliteration and the WASM data size are **not yet verified**. Mitigation: hide it behind a `Transform` trait in the core, pin the crate version, and verify both before committing to the transliteration preset (ADR-0008).
- **WASM scan speed** on 10M Entries depends on the browser's SIMD support. Benchmark early.
- **The Export cache can grow** with many distinct Rule sets. Monitor it and cap it with LRU eviction. The default cap is 2 GiB of stored Chunk bytes (`LOCATE64_EXPORT_CACHE_BYTES`): one Rule set's Export of a 10M-Entry Database is about 241-249 MB stored (24 MB at 1M), so three retained versions count about 0.75 GB; building one takes about 8 s and 1 GB over the Index (`docs/benchmarks.md`, "Export and sync"). A change spread evenly over the path order makes every Chunk new (full re-download).
