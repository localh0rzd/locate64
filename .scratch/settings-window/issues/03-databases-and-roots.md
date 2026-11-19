# 03: Databases and Roots section

**What to build:** Add/rename/remove Databases; add Roots via a folder-picker command; Published path defaults to the Scan path until edited, with help text; exclusion globs with presets (`**/node_modules`, `**/.git`, caches); per-Database "stay on one filesystem" (on) and "follow symlinks" (off) with warnings; validation for invalid globs, relative Published paths and overlapping Roots; removing a Database asks whether to delete its Index file (stories 10–16, 23).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Picking a folder fills both paths; editing the Scan path keeps updating an unedited Published path only
- [ ] Each invalid input is flagged on its field
- [ ] Presets insert the listed globs once
- [ ] Removing a Database emits a delete-Index command only after the user chooses it

## Comments

- From settings-window/01: Config errors reach the model as English text under `settings-error-config-invalid` (`problem` arg), one at a time (Config stops at the first), and Root-level errors are mapped to the Database row. Give Config problems their own codes and add Root-level fields here.
