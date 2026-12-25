# Spec: Update error list

Status: done

Vocabulary follows CONTEXT.md (Update, Index, Database, Server, Admin, Published path) plus the new term **Error list** (below). Settled with the user on 2026-12-15. ADR-0020 records the storage decision.

## Problem Statement

An Update of a large tree can fail on many paths: a dead mount, a folder without read permission, a FUSE filesystem that errors on every file. The Settings window then shows five lines and "… and 171,696 more". The rest is gone: the core finds every error, but the GUI keeps only the first 200 lines of the child's stderr, and the Server records only 50 per Update. I cannot see which folders cause them, so I cannot fix the permissions or add an Exclusion.

## Solution

Every succeeded Update stores its full **Error list** beside the Index, compressed, replacing the previous one. Wherever the last Update's errors are shown, a **Show all…** link opens an **Error list window**. With 171k rows, the window does not start with a flat list. It starts with a summary: the errors grouped by message, then by the folder they gather under. Each group says how many errors it holds and opens into its subfolders and finally into single paths. Only the rows on screen are drawn. A filter field narrows the list, and "Copy all" copies every error as `path: message` lines.

This applies to local Databases and Server Databases, in the desktop GUI and the web app. The Server serves the stored file to Admins as it is, and each client decodes and groups it with the same core code.

## Glossary addition (CONTEXT.md, Indexing)

**Error list**: The paths the last succeeded Update of a Database could not read, each with its message, stored beside the Index and replaced by the next succeeded Update. A failed or cancelled Update leaves it alone, like the Index. _Avoid_: error log, scan log.

## User Stories

1. As a desktop user with a local Database, I want "Show all…" under the last Update's errors, so that I can see all 171,701 of them and not just five.
2. As a desktop user, I want the errors grouped by folder, with counts, so that I see that 170,000 of them come from one directory I should exclude.
3. As a desktop user, I want the errors also split by message, so that "Permission denied" in one folder and "Input/output error" on a dead mount don't blur together.
4. As a desktop user, I want to filter the list by text, so that I can check whether one path failed.
5. As a desktop user, I want "Copy all", so that I can paste the list into an editor or a bug report.
6. As a desktop user, I want the window to open fast and scroll smoothly with 200,000 errors, so that a large list does not freeze the GUI.
7. As a CLI user, I want `locate64 errors <database>`, so that I can grep the full list of the last Update.
8. As an Admin in the desktop GUI, I want the same "Show all…" for a Server Database, so that I can see why a Server Update reported errors.
9. As an Admin in the web app, I want "Show all…" in a Database's Update history, so that I don't need the desktop GUI for this.
10. As an Admin, I want "Show all…" only on the Update whose list is stored, so that an older Update's 50 lines are never paired with a newer full list.
11. As a User who is not an Admin, I want nothing to change, so that paths outside my Access rules are never shown to me.
12. As anyone, I want a Database with no errors to store nothing, and a deleted Database to leave no Error list behind.
13. As a user who cares about SSD wear, I want the list compressed and written once per succeeded Update, so that 171k paths cost a few MB, not tens.

## Implementation Decisions

- **Storage (core, `update.rs`).** `error_list_path(data_dir, database) -> PathBuf` gives `<database>.errors.zst`. After the Index is written, `update_locked` writes the Error list with `fsutil::atomic_write`: the Index version first, then each error, zstd-compressed with `ruzstd`'s encoder (already a dependency; fastest level). When the Update found no errors, the file is removed instead. A failed or cancelled Update does not touch it. `index_files` (or whatever deletes a Database's files) includes it, so deleting a Database removes it. `remove_tmp_debris` covers its temp file. Exports and Syncs do not carry it.
- **File format.** A small, versioned, line-based format, so it streams: a header line `locate64-errors 1 <index_version> <error_count>`, then one error per line using the existing `format_path_error_line` / `parse_path_error_line` (paths with newlines are escaped the same way they are on stderr today). Readers reject an unknown format version.
- **Reading (core).** `read_error_list(bytes) -> Result<ErrorList, ...>` and `ErrorList { index_version, errors: Vec<PathError> }`. Shared by the CLI, the GUI, the Server (for its own tests only: it serves bytes), and wasm.
- **Grouping model (core, new `error_list` module, no I/O).** `ErrorListModel::new(ErrorList)` builds the summary once:
  - Top level: one group per distinct message, largest first.
  - Inside a message group, a folder tree of the error paths, where each folder carries its error count. A chain of folders with a single child is collapsed into one row (`/home/x/.cache/foo/bar`), so the first level shows where the errors actually split. Children sort by count, largest first, then by name.
  - A folder row with up to 3 errors (one constant) shows its paths instead of a further level.
  - Events: toggle a row open/closed, set the filter text, ask for rows `[start, end)` of the flattened visible list, "Copy all" (returns the text, the host puts it on the clipboard). The filter keeps errors whose path or message contains the text (case-insensitive, as the Query's plain text does) and rebuilds the grouping over them. All groups start closed except when there is only one message group, which starts open.
  - The model keeps memory near the list's own size: folder nodes are shared path prefixes, rows are computed per request rather than stored for all 200k.
- **CLI.** `locate64 errors <database>` prints the stored list as `path: message` lines to stdout, exits 0 with nothing printed when there is none, and errors on an unknown Database.
- **Server.** `GET /api/v1/admin/databases/{name}/errors` (Admin only, like the other `/admin/databases` routes) returns the stored file bytes as `application/zstd`, with an `X-Locate64-Index-Version` header; 404 `no_error_list` when there is none. An Update record whose Index version matches gets `"error_list": true` in the Update history response, so clients know which record to put "Show all…" on. The Server records `index_version` on its Update records if it does not already. `locate64-client` has no method for it: the desktop GUI asks through its own transport and the web app through `fetch` (`settings-save/13` removed the unused `Client::error_list`).
- **Desktop GUI.** The Update block (local and Server Databases) gets a "Show all…" link after the "… and N more" line when an Error list exists; the Server section's Update history gets it on the record marked `error_list`. It opens one Error list window per Database (a second click focuses it). The window renders the model's rows in a Slint `ListView` (only visible rows are created), each row with its count, an open/close arrow, the folder or path elided in the middle, and its message. Loading and grouping run off the UI thread; the window shows "Loading…" until then.
- **Web app.** `AdminUpdateHistory.svelte` gets "Show all…" on the record marked `error_list`. It opens a dialog that fetches the bytes and hands them to the wasm `ErrorListModel` (wasm exposes it like `SettingsWindowModel`), and renders a windowed list (only visible rows in the DOM).
- **Labels.** English: "Show all…", window title "Errors of the last Update: {database}", "{count} errors", "Copy all", "Filter", "Loading…", "No errors match". German: "Alle anzeigen…", "Fehler der letzten Aktualisierung: {database}", "{count} Fehler", "Alle kopieren", "Filtern", "Wird geladen…", "Keine passenden Fehler". Message ids `ui-error-list-*`.

## Testing Decisions

- **Core:** round trip of write and read, including a path with a newline and non-UTF-8 lossy names; header rejection of an unknown version; a 0-error Update removes the file; a failed and a cancelled Update keep the previous one; deleting a Database removes it. Grouping table tests: message split; single-child chain collapse; ordering by count then name; the small-folder cutoff; filter rebuild; row window requests at the start, middle and end; open/close changes row counts; copy-all text. A 200k-error synthetic list builds and serves a 50-row window within a generous time bound (a debug-build smoke test, not a benchmark).
- **CLI:** `locate64 errors` prints the list, prints nothing when there is none, fails on an unknown Database.
- **Server:** API tests in the existing style: Admin gets the bytes and header; a User gets 403; 404 without a list; history marks only the matching record.
- **GUI:** row-builder tests for when "Show all…" appears; the hand check list gains "open the Error list of a Database with many errors, filter, open a folder, copy all".
- **Web:** jsdom tests: the link appears only on the marked record; the dialog renders only a window of rows; filter and open/close call the model.
- SSD-friendly builds (`scripts/cargo-dirs.sh`, one test binary per crate).

## Out of Scope

- Keeping Error lists of older Updates (only the last succeeded one).
- "Exclude this folder" from a row: a natural next step, as its own feature.
- Error lists for Synced indexes (they come from another machine's Update).
- Showing errors of a running Update before it ends.
