# Test seams

How tests wait, tell time and reach into components. Reuse these; don't add a new shape.

## Waits

Each crate's integration tests have one `until(what, cond)` in their test support (core `tests/common/mod.rs`, GUI `tests/support.rs`, Server `tests/support/mod.rs` (async), CLI `tests/cli.rs`). All four give up after 10 s, poll every 2 ms and fail with `timed out: {what}`. Call it directly; don't wrap it. Never sleep a fixed time in a test: wait on an observable event, or on `until`.

## Clocks

Use the crate's own clock type; add one only for a new crate.

- core: `UpdateClock`, a borrowed `Fn() -> Duration` (core builds for wasm32, where `Instant::now` panics).
- GUI: `Clock` / `ManualClock`, monotonic `Instant` with `real_wait`, for UI timers.
- Server: `Clock` / `ManualClock`, Unix seconds with an async `wait_until`.

## Hooks

- A hook a test **injects** is `#[doc(hidden)]` and set on whatever the component is built from: a builder method on core's `UpdateOptions`, a field of the Server's `UpdateSettings` / `SearchSettings`, a field of the GUI's `SsoFlow`. A constructor variant (`Latest::spawn_observing`) counts as built from.
- A hook a test **observes** is a `#[doc(hidden)]` method on the component (`running_probes`, `cached_entries`).
- Values with several parts are a named struct, not a tuple (`LockRetry`, like the GUI's `single_instance::Timing`).

Exceptions, kept on purpose:

- `format::pin_date_format` (GUI): the date format is read from a thread-local deep inside rendering, with no component to build, so the test pins it for its thread; a guard undoes it.
- `Index::folder_size_pass_for_bench` and `FolderSizePass` (core): for the benchmarks (`docs/benchmarks.md`), not tests; they time private work.

## Log capture

Tests read the Server's operational log through a `tracing` subscriber, never a sink: `LogCapture::install()` (`crates/locate64-server/src/test_log.rs`, shared with the CLI and GUI tests by `#[path]`) makes one per thread and returns the lines (`lines()`, `line_containing`). It is **pinned to the test's thread**: it works because tests run on a current-thread runtime or call `block_on` on that thread, and because the Server spawns only through `crate::task` (`spawn`, `spawn_in`, `spawn_blocking`, and the executor of hyper's HTTP/2 connections), which carries the caller's subscriber into the task. `clippy.toml` in the Server crate forbids `tokio::spawn` and `spawn_blocking` elsewhere; a new spawn site goes through `crate::task`, or its events vanish from the capture. A second `install` on a thread replaces the first. `install()` captures at info, the default level; `install_debug()` at debug, as with `-v`, for a test of a debug event. Install before the Server starts (its tasks take the subscriber that is current when they are spawned).
