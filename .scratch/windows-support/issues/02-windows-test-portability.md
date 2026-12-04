# 02: Windows test portability

**What to build:** Make the tests that are ignored on Windows because of their fixtures run there. Found in the review of packaging-deployment/02 (first Windows run of the test suite).

**Blocked by:** none

**Status:** done

The fixtures write POSIX paths such as `/data/media` or `/mnt/a` as Scan paths, which are not absolute on Windows. Where a test only loads a fixture, packaging-deployment/02 added `portable_roots` (core `tests/common/mod.rs`) which puts `C:` in front of each `scan_path = "/..."`; those tests now run on Windows. The tests below still build or assert POSIX paths (the text they compare with, the Published path default `C:/data/photos` against `/data/photos`, JSON API requests and answers that echo the path) and carry `#[cfg_attr(windows, ignore = "windows-support/02: ...")]`:

- core `config` (6), `settings_window` (9), `settings_window_databases` (12), `settings_window_transforms` (3)
- gui `settings_rows::errors_show_on_the_line_they_belong_to` (1)
- Server `audit` (1), `databases` (9), `first_run` (6), `updates` (7): the Admin API requests and seed files name `/mnt/a`, `/data/media` and so on, and assert the same text back

Not in this ticket (they have their own reason): `windows-support/01` (cli `remote`, 7 tests), `content-access/11` (gui `preview`, 2 tests), `content-access/13` (gui thumbnail cache test), and two cli tests that need file names Windows does not allow (a quote or backslash, a newline).

- [x] The ignored tests above build their paths from one portable root helper in each crate's test support (Server and GUI have none yet)
- [x] No test is ignored with `windows-support/02`

## Comments

- 2026-12-04, orchestrator: done. 54 tests now run on Windows (core 30, gui 1, Server 23).
  - **Helpers:** core `tests/common/mod.rs` has `portable_roots` (rewrites `scan_path` keys in a config text) and a new `root()` (paths a test builds or asserts). The Server and the gui include that module through `#[path]`.
  - **Product bug found:** `PROBE_ROOT` in `crates/locate64-server/src/definitions.rs` was `/probe`, which is not absolute on Windows, so every Admin API create or update of a Database returned 400 there.
    - It is now `C:/probe` on Windows. `databases::the_admin_creates_a_database_with_roots_and_sees_it_listed` covers it, since that test now runs on Windows.
  - **SVG on Windows:** the SVG renderer is not available off unix. That product gap is split out as windows-support/03.
  - **POSIX:** not run here (Windows only). Both helpers return their input unchanged off Windows.
