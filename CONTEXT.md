# locate64

A cross-platform file-name search tool in the spirit of locate32: it indexes file names together with sizes and timestamps, and searches that index from a CLI, a native GUI, or a web app — either locally or against a server.

## Language

### Indexing

**Database**:
A named, independently updated collection of Entries covering one or more Roots.
_Avoid_: catalog, volume, db file

**Root**:
A directory tree that a Database scans, together with its exclusions.
_Avoid_: share, mount, location

**Exclusion**:
A gitignore-style pattern for paths an Update skips. A skipped path leaves no Entry and the scan does not descend into it.
_Avoid_: ignore rule, filter, skip list

**Global exclusion**:
An Exclusion from the config-wide list that applies to every Root unless that Root opts out.
_Avoid_: default exclusion, ignorelist

**Scan path**:
The path under which the indexer actually reads a Root (e.g. inside a container).
_Avoid_: real path, internal path

**Published path**:
The path under which a Root's Entries are shown to users and from which Remap rules start.
Always `/`-separated and starting with `/`; on Windows `C:\Users\x` publishes as `/C:/Users/x` and a UNC Root as `//host/share/...` (ADR-0006).
_Avoid_: display path, external path, host path

**Entry**:
One indexed file, directory or symlink with its name, size, timestamps and flags.
_Avoid_: record, item, file (when the indexed metadata is meant)

**Index**:
The stored, searchable form of a Database at one Index version.
_Avoid_: database file, cache

**Local data directory**:
The directory where `locate64 update` writes Index files and from which Local searches and the desktop GUI read them.
_Avoid_: data dir, index dir (unqualified)

**Index version**:
An immutable snapshot identifier of an Index, produced by each update.
_Avoid_: revision, generation, ETag

**Folder size**:
The total size of all Entries under a directory that the viewer can see, derived from the Index rather than stored in it.
_Avoid_: directory size, du size, disk usage

**Update**:
A scan that produces a new Index version of a Database. It ends succeeded, failed or cancelled. A cancelled Update was stopped on request and, like a failed one, leaves the previous Index version in place.
_Avoid_: refresh, reindex, sync

**Update progress**:
A running Update's live snapshot: phase (scanning, building, writing), files and folders scanned, their total size, a recently scanned directory, errors so far and start time. Percent and time left are only estimates from the previous Update.
_Avoid_: status, indexing state

**Error list**:
The paths the last succeeded Update of a Database could not read, each with its message, stored beside the Index and replaced by the next succeeded Update. A failed or cancelled Update leaves it alone, like the Index.
_Avoid_: error log, scan log

**Transform**:
An ICU text transform (e.g. accent folding, transliteration) configured per Database and applied to names at Update time.
_Avoid_: normalization (which is always-on NFC + case folding), filter

**Folded name**:
An Entry's name after the Database's Transform has been applied.
_Avoid_: alias, ascii name

### Searching

**Query**:
A text expression in the shared query language, e.g. `*.mkv size:>1G -sample`.
_Avoid_: search string, filter

**Query time zone**:
The time zone a Query's calendar dates (`modified:2024-03-15`) are read in: the searcher's own, which a client sends with a Server search. A Server search that sends no zone uses UTC.
_Avoid_: server time, local time (ambiguous between client and Server)

**Hit**:
An Entry that matches a Query.
_Avoid_: result (for a single match), match

**Source**:
Where Hits come from: a local Database or a Database on a Server.
_Avoid_: backend, provider

**Server search**:
A Query evaluated by the Server, which returns Hits.
_Avoid_: remote search

**Local search**:
A Query evaluated by a client against a Synced index.
_Avoid_: offline search, client search

**Streaming mode**:
Server search that switches to sending Hits as they are found, with sorting done on the client, once a Query exceeds the time threshold.
_Avoid_: live results

**Ranked order**:
The default order of Hits: exact name matches first, then prefix matches, then substring matches, ties broken by path.
_Avoid_: relevance, score, best match

**Start panel**:
What the search window shows before a Query is entered: recent History, Saved searches, a syntax cheat sheet and Source status.
_Avoid_: home screen, dashboard, welcome page

**Action bar**:
The slim bar of file actions (open, open folder, copy path, …) shown while Hits are selected.
_Avoid_: toolbar (which is the Query/filter row), selection bar

**Saved search**:
A named Query with its view settings, stored locally or in the user's Server account.
_Avoid_: bookmark, favorite

**Hit link**:
A web address of a Server's web UI that opens one Hit for whoever follows it: the search window with that Hit selected and previewed, within the follower's own Permission. Unlike a Web link it points at locate64 itself, not at another file server.
_Avoid_: share link, permalink, web link

**Window state**:
What the web UI's address carries about the open search window, kept current as the window changes, so that reloading the page brings the window back as it was: the Query, the checked Sources, the focused Hit (shown, not a scroll offset), the view settings, the Viewer open on that Hit, the open phone sheet, and the Settings dialog with its category. Selections of several Hits, menus and notices are not part of it. Unlike a Hit link it describes a whole window, not one Hit, and is not meant to be passed on; unlike a Saved search it is not stored anywhere but the address.
_Avoid_: window address, view link, permalink, session state

**Navigation history**:
The browser's Back and Forward list as the web UI fills it: one entry for each change Back should undo (leaving the Start panel for a Query, opening the Viewer, a phone sheet or the Settings dialog), each carrying the Window state at that point. Editing the Query, checking Sources, focusing another Hit or changing view settings updates the current entry instead of adding one. Unlike the History it holds whole windows, not typed Queries, and lives only in the browser tab.
_Avoid_: browser history, back stack, undo history

### Distribution

**Server**:
A `locate64 serve` instance that hosts Databases for Users over HTTP.
_Avoid_: daemon, host

**Service**:
A Server registered with the operating system's service manager (systemd or the Windows Service Control Manager), so that it starts at boot and stops with the system.
_Avoid_: daemon, background server, system server

**Server data directory**:
The directory holding one Server's own state: its Users and settings, its Indexes, its Export cache and its TLS certificate. Separate from the Local data directory, even on the same machine; a Service merely uses a different default for it.
_Avoid_: data dir, state dir (unqualified)

**Public URL**:
The complete address people use to reach a Server's web UI from outside, when it differs from what the Server sees itself (a reverse proxy, a port forward). Every address the Server hands out (Hit links, sign-in links, the single sign-on callback) starts with it when set.
_Avoid_: external URL, base URL, host name

**Tunnel**:
A connection the Server opens outward to Cloudflare, so that browsers can reach its web UI at the Public URL without an open port. It has a fixed address and belongs to one Server.
_Avoid_: Cloudflare proxy, quick tunnel, remote access

**Chunk**:
A content-addressed piece of a serialized Index (or of its Folded names).
_Avoid_: block, segment, shard

**Chunk list**:
The ordered list of Chunk hashes that makes up one Export at one Index version.
_Avoid_: manifest, index file

**Export**:
The serialized Index that a particular Rule set is allowed to see.
_Avoid_: dump, download

**Synced index**:
A client's locally reconstructed copy of an Export, assembled from Chunks.
_Avoid_: mirror, replica, cache

### Access

**User**:
An account on a Server; one User is the Admin with full rights.
_Avoid_: account, login

**Guest**:
The built-in principal that serves requests without credentials on a Server with guest access on. It cannot sign in and sees only what its own Access rules grant.
_Avoid_: anonymous user, public user, visitor (when the principal is meant)

**Access rule**:
A per-Database allow or deny rule for a subtree, granting a Permission to a User or the Guest.
_Avoid_: ACL, filter, restriction

**Rule set**:
The effective combination of Access rules that applies to a User for a Database.
_Avoid_: profile, policy

**Permission**:
Either `metadata` (may see Entries) or `content` (may also fetch thumbnails, previews and file bytes).
_Avoid_: role, right

### Client-side paths

**Remap rule**:
A client-defined prefix substitution from a Published path to the path where the client can reach the same file.
_Avoid_: mapping, alias, mount rule

**Web link**:
A Server-stored rule from a Published path prefix to a web address that serves the same files (a copyparty or other web file server), so a Hit can be opened in a browser. The Admin sets Web links for everyone; a User may add their own, which win over the Admin's on the same prefix. The Server works out each Hit's address for the viewer, whatever their Permission; the target server does its own access checks. Unlike a Remap rule it is not per client and its target is a URL, not a path.
_Avoid_: URL mapping, web remap, share link

**Web folder link**:
The address, under the Web links, of the folder that holds a Hit, or of the Hit itself when it is a folder: where a browser shows the Hit among its neighbours. The Server works it out like a Hit's Web link, from the folder's own Published path, so a file whose Published path is exactly a Web link's prefix gets its folder's link from whichever rule covers that folder, or none.
_Avoid_: web path, parent web link
