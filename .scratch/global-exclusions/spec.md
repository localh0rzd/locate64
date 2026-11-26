# Spec: Global exclusions

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §3, §5 and ADR-0010, ADR-0011.

## Problem Statement

Each Database I index fills up with `node_modules`, `.git`, `__pycache__`, `.venv` and similar folders: millions of Entries I never search for, which slow down Updates and clutter my Hits. Today I can only exclude them per Root, so I have to repeat the same globs on every Root of every Database and remember to add them to each new Root. The glob syntax also surprises me: `node_modules` only matches at the top of the Root, so I have to know to write `**/node_modules`.

## Solution

Each config has one **Global exclusion** list that applies to every Root of every Database. Exclusions (global and per-Root) use gitignore-style patterns: a bare name matches at any depth, a leading `/` anchors to the Root, and a trailing `/` matches directories only. A Root can opt out of the global list. The Settings window has a "Global exclusions" block, locally and in the Server's Admin section, with a button that adds a preset of common development folders, a hint that changes apply at the next Update, and an "Update all now" button. Each Update reports how many directories its Exclusions skipped.

## User Stories

1. As a user, I want to list patterns once in a global list, so that every Root of every Database skips them.
2. As a user, I want to write `node_modules` and have it match at any depth, so that I don't need to know about `**/`.
3. As a user, I want `/build` to match only at the top of a Root, so that I can still anchor a pattern.
4. As a user, I want `target/` to match only directories, so that a file named `target` is still indexed.
5. As a user, I want my Root's own Exclusions to use the same syntax as the global list, so that there is only one syntax to learn.
6. As a user, I want a Root's own Exclusions to apply in addition to the global list, so that I can exclude extra things in one place.
7. As a user, I want to turn the global list off for one Root, so that a Root holding e.g. project backups keeps their `.git` folders.
8. As a user, I want an excluded folder to leave no Entry at all, including the folder itself, so that Hits and Folder sizes contain nothing from it.
9. As a Windows or macOS user, I want `.git` to also exclude `.GIT`, so that patterns behave like my case-insensitive filesystem.
10. As a Linux user, I want patterns to respect case, so that `Build` and `build` stay distinct.
11. As a user, I want an invalid pattern in the config file to be reported as a config error naming the pattern, so that I notice it instead of silently indexing everything.
12. As a user, I want the Settings window to reject an invalid pattern as I add it, with an inline error, so that I can't save a broken config.
13. As a user, I want a "Global exclusions" block at the top of the Databases page, so that I find it where I manage Databases.
14. As a user, I want an "Add common development folders" button, so that I don't have to type the usual list.
15. As a user, I want the preset button to add only the patterns I don't have yet, at the end, so that pressing it twice changes nothing and my order is kept.
16. As a user, I want to remove any pattern, including preset ones, so that nothing is hidden or forced on me.
17. As a user, I want no Exclusions applied that I can't see in my config, so that I'm never surprised by missing files.
18. As a user, I want a hint that changes apply at the next Update and an "Update all now" button, so that I don't think the feature is broken when old Entries are still there.
19. As a user, I want each Update to report how many directories Exclusions skipped, so that I can see the list is working.
20. As a CLI user, I want `locate64 update` to print that count, so that scripts and terminal users see it too.
21. As an Admin, I want a Server-wide Global exclusion list, so that every Server Database skips the same folders.
22. As an Admin, I want to edit the Server's list in Admin → Databases, so that I don't need shell access.
23. As an Admin running in Docker, I want to set the list with `LOCATE64_EXCLUDE` (comma-separated) or in the seed file, so that the deployment is declarative.
24. As an Admin, I want the list to be read-only in the Admin section, with the reason, when the seed file or environment sets it, so that I know why my edits won't stick.
25. As an Admin, I want to opt a Server Root out of the global list in the seed file and in the Root edit form, so that the Server behaves like the desktop.
26. As an Admin, I want the Server's Update history to show the excluded-directory count, so that I can check the list on the Server too.
27. As a user, I want Folder size to never count excluded content, so that totals match what the Database covers (ADR-0010).

## Implementation Decisions

- **One matcher in core.** `locate64-core` compiles a Root's effective Exclusions (the global list unless `global_exclude = false`, then the Root's own) into one matcher. The scanner asks it "is this Root-relative path, which is or isn't a directory, excluded?" Everything else (config, Server, GUI validation) uses the same compile function, so syntax, case rules and errors are defined once.
- **Pattern rules** (ADR-0011): a pattern without `/` (ignoring a trailing one) gets `**/` prepended; a leading `/` is stripped and anchors the pattern; a trailing `/` is stripped and makes the pattern match directories only. `*` does not cross `/`. The scanner already knows whether a child is a directory before deciding to descend, so the directory-only test needs no extra `stat`. Case-insensitive on Windows and macOS (`cfg` on target OS), case-sensitive elsewhere.
- **Existing Root exclusions** switch to these rules without migration. Existing tests that relied on a bare pattern matching only at the top level are updated to use `/`.
- **Config file (desktop / standalone):** a top-level `exclude = [ ... ]` array in `config.toml`, and a per-Root `global_exclude` boolean that defaults to `true`. An invalid pattern in either list is a `ConfigError` naming the pattern and where it is. The GUI edits the file with `toml_edit` like other settings, preserving formatting.
- **Settings window (shared model):** a Global exclusions section at the top of the Databases page with add (validated with the core compile function, inline error, nothing saved on error), remove, "Add common development folders", the hint "Applies at the next Update", and "Update all now". Each Root row gets a "Use global exclusions" switch. The preset is: `node_modules/`, `.git/`, `.hg/`, `.svn/`, `__pycache__/`, `.venv/`, `.tox/`, `.mypy_cache/`, `.pytest_cache/`, `.gradle/`, `.next/`, `.nuxt/`, `.terraform/`. The preset button appends missing entries in this order and leaves existing ones in place. Case: an existing entry counts as present only when its text is exactly the same.
- **Server:** the global list lives in the Server's SQLite state. The seed file's top-level `exclude` and `LOCATE64_EXCLUDE` (comma-separated, empty means unset) set it and make it managed (`managed_by: "seed"|"env"`), so it is overwritten on each start and read-only in the Admin section. Endpoints (Admin only): `GET /api/v1/admin/exclude` → `{patterns, managed_by}`, and `PUT /api/v1/admin/exclude` with `{patterns}`, which returns a 400 with per-pattern problems for invalid patterns, or a refusal when managed. Roots in `GET/PUT /api/v1/admin/databases` gain `global_exclude`. `LOCATE64_DATABASE_<NAME>_EXCLUDE` keeps its meaning (added to every Root of that Database).
- **Update reporting:** the scan counts excluded directories (one counter; excluded files are not counted). `UpdateReport` exposes it, `locate64 update` prints it, the Server's `UpdateRecord` stores it, and the Admin Update history shows it.
- **Scope of effect:** changes apply at the next Update. Nothing rewrites an existing Index.

## Testing Decisions

- **Matcher semantics through the core API:** build a fixture tree on disk (tempdir), run an Update with a given config, then search and assert which Entries exist. Cover a bare name at depth, a leading `/` anchor, trailing `/` for a directory vs a file of the same name, global plus Root lists combined, `global_exclude = false`, and that the excluded directory's own Entry is absent and its Folder size never counted. Test case folding with a `cfg`-gated test per platform.
- **Config parsing:** `Config::parse` on TOML strings: the top-level list, the per-Root flag defaulting to true, and an invalid pattern in either place giving a `ConfigError` that names it.
- **Settings window model:** the existing event/command test style (`tests/settings_window_databases.rs`): add valid/invalid pattern, remove, the preset is idempotent and appends, the Root switch toggles, "Update all now" emits the Update command, and Server variants with `managed_by` are read-only.
- **Server:** seed and env precedence (in the existing `seed.rs` test style), the admin endpoints including 400 and the managed refusal, and that a Server Update respects the list.
- **Update count:** `UpdateReport` reports the number of excluded directories for a fixture tree.
- Follow the SSD-friendly build rules (`scripts/cargo-dirs.sh`, one test binary per crate).

## Out of Scope

- Negation patterns (`!pattern`).
- A Database-level list in the desktop config.
- Built-in default Exclusions.
- Excluding by size, age or other metadata.
- Reading `.gitignore` / `.ignore` files from inside the scanned trees.
- Removing already-indexed Entries before the next Update.
- Counting excluded files (only directories are counted).

## Further Notes

- Choose the preset entries carefully: generic names like `target`, `build` and `dist` often hold real user content, so they are left for users to add by hand.
- The change in Root exclusion meaning is acceptable only because there are no released configs. Revisit if that changes before this lands.
