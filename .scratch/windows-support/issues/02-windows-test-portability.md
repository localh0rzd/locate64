# 02: Windows test portability

**What to build:** Make the tests that are ignored on Windows because of their fixtures run there. Found in the review of packaging-deployment/02 (first Windows run of the test suite).

**Blocked by:** none

**Status:** needs-triage

The fixtures write POSIX paths such as `/data/media` or `/mnt/a` as Scan paths, which are not absolute on Windows. Where a test only loads a fixture, packaging-deployment/02 added `portable_roots` (core `tests/common/mod.rs`) which puts `C:` in front of each `scan_path = "/..."`; those tests now run on Windows. The tests below still build or assert POSIX paths (the text they compare with, the Published path default `C:/data/photos` against `/data/photos`, JSON API requests and answers that echo the path) and carry `#[cfg_attr(windows, ignore = "windows-support/02: ...")]`:

- core `config` (6), `settings_window` (9), `settings_window_databases` (12), `settings_window_transforms` (3)
- gui `settings_rows::errors_show_on_the_line_they_belong_to` (1)
- Server `audit` (1), `databases` (9), `first_run` (6), `updates` (7): the Admin API requests and seed files name `/mnt/a`, `/data/media` and so on, and assert the same text back

Not in this ticket (they have their own reason): `windows-support/01` (cli `remote`, 7 tests), `content-access/11` (gui `preview`, 2 tests), `content-access/13` (gui thumbnail cache test), and two cli tests that need file names Windows does not allow (a quote or backslash, a newline).

- [ ] The ignored tests above build their paths from one portable root helper in each crate's test support (Server and GUI have none yet)
- [ ] No test is ignored with `windows-support/02`

## Comments
