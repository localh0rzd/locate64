# 01: Core stores the Error list; `locate64 errors`

**What to build:** Each succeeded Update writes its full Error list to `<database>.errors.zst` beside the Index, after the Index, with `fsutil::atomic_write`. The format is a header line `locate64-errors 1 <index_version> <error_count>`, then one `format_path_error_line` line per error, zstd-compressed with `ruzstd`'s encoder. An Update with no errors removes the file; a failed or cancelled one leaves it. Add `error_list_path`, `read_error_list(bytes)` and `load_error_list(data_dir, database)` returning `ErrorList { index_version, errors }`. Deleting a Database removes the file, and temp debris is cleaned with the Index's. Exports and Syncs do not carry it. The CLI gains `locate64 errors <database>`. See spec "Implementation Decisions" (Storage, File format, Reading, CLI) and ADR-0020.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Round trip of write and read, including a path with a newline and a lossy non-UTF-8 name
- [ ] An unknown format version is rejected
- [ ] 0 errors removes the file; a failed and a cancelled Update keep the previous one
- [ ] Deleting a Database removes its Error list; an Export does not include it
- [ ] `locate64 errors`: prints `path: message` lines; prints nothing and exits 0 without a list; fails on an unknown Database

## Comments
