# 05: TOML config, scanner and Update from a real directory

**What to build:** The second entry to the core seam: a Database definition → Update → Index on disk → Query. The Config module parses and validates the TOML (Databases, Roots with Scan path, optional Published path defaulting to the Scan path, glob exclusions, one-filesystem option, Transform name) and rejects unknown Transforms, missing Roots and invalid globs before scanning. The Scanner walks Roots in parallel, records each Entry (name, parent, size for files, mtime, btime where available, type, flags hidden/system/readonly/symlink), records symlinks without following them, stays on one filesystem unless configured otherwise, applies exclusions, reads via the Scan path and emits Published paths (ADR-0006). Per-path errors are counted and reported, never fatal. The Index writer stores the Index in the platform data directory (overridable), and the reader opens it via mmap. Tests create real trees in a temp dir.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Config validation errors name the Database, Root and problem
- [ ] A temp tree's files, dirs and symlinks are all searchable after an Update, with correct size, mtime, type and flags
- [ ] Symlinks (including a symlink loop) are recorded and never followed
- [ ] Exclusion globs remove matching subtrees
- [ ] With the default, a Root does not cross into another filesystem (test where the platform allows; skip otherwise)
- [ ] Hits show the Published path when it differs from the Scan path
- [ ] An unreadable subdirectory is counted in the error report while the Update succeeds
- [ ] btime is present where the OS provides it and absent otherwise
