# 03: Databases and Roots section

**What to build:** Add/rename/remove Databases; add Roots via a folder-picker command; Published path defaults to the Scan path until edited, with help text; exclusion globs with presets (`**/node_modules`, `**/.git`, caches); per-Database "stay on one filesystem" (on) with a warning; validation for invalid globs, relative Published paths and overlapping Roots; removing a Database asks whether to delete its Index file (stories 10–16, 23).

**Blocked by:** 01

**Status:** done

- [x] Picking a folder fills both paths; editing the Scan path keeps updating an unedited Published path only
- [x] Each invalid input is flagged on its field
- [x] Presets insert the listed globs once
- [x] Removing a Database emits a delete-Index command only after the user chooses it

## Comments

- From settings-window/01: Config errors reach the model as English text under `settings-error-config-invalid` (`problem` arg), one at a time (Config stops at the first), and Root-level errors are mapped to the Database row. Give Config problems their own codes and add Root-level fields here.
- Done: Config problems have codes (`ConfigProblem`: DatabaseName, Transform, NoRoots, Empty/RelativeScanPath, Empty/RelativePublishedPath, InvalidGlob, InvalidGlobSet, DuplicatePublishedPath { root }, OverlappingRoots { root, other }); the settings model maps each to its field (Root-level errors on the Root's Scan/Published path or exclusions, the rest on the Database row). Databases can be added and removed; removal asks whether to delete the Index file and emits `DeleteIndex` only after the user chose it and the write succeeded (skipped if a reload names the Database again). Roots: `PickFolderRequested` → `PickFolder { target }` → `FolderPicked`; Published path follows the Scan path until edited, and emptying it follows again; help text and a default marker. Exclusions with add/remove and three presets inserted once. Per-Database "stay on one filesystem" with a warning when off. TOML edits keep formatting.
- Human decisions: (1) the follow-symlinks option is dropped — symlinks are never followed and the `follow_symlinks` key is rejected as unknown (spec, design.md updated). (2) Overlapping (equal or nested) Scan paths within one Database are rejected by core Config, not only by the settings model (local-index-core spec updated). Existing configs with nested Scan paths now fail to load — worth a release note.
- Not done: the GUI host's `PickFolder` is a no-op (folder dialog comes with settings-window/16 pass 2); Config still stops at the first problem, so only one error shows at a time; no `.ftl` entries (English stopgaps in `format.rs`).
