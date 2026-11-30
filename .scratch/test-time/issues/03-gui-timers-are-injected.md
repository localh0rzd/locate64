# 03: GUI timers run on an injected clock

**What to build:** The GUI crate's tests never sleep to let a TTL, timeout or poll interval pass.

**Blocked by:** 01

**Status:** done

Sleeps in `crates/locate64-gui/tests/`: `exists.rs` (1.7 s past a 1.5 s TTL, and 10–150 ms waits), `single_instance.rs` (a first instance that listens only after 3 s; a peer trickling a byte every 250 ms against `PEER_TIMEOUT` = 2 s), `icons.rs` (50–100 ms), `server.rs` (5–200 ms), `sso.rs`, `desktop.rs`, `protocol_cli.rs`, `update_host.rs` (10–100 ms), `preview.rs`, `settings.rs`. The code reads `Instant::now()` directly (`exists.rs`, `single_instance.rs`) or sleeps on constants (`single_instance.rs` 25 ms, `config_watch.rs`, `desktop/os_appearance.rs`, `thumbnails/freedesktop.rs`).

- [x] `ExistenceChecker` takes a clock (its `CheckerConfig` or constructor); the TTL and timeout tests move it instead of sleeping
- [x] `single_instance`'s `PEER_TIMEOUT` / `CONNECT_WAIT` / `ACK_WAIT` become settings the tests pass (the shipped values unchanged), or go through a clock, so the slow-first-instance and trickling-peer tests run in well under a second without fixed sleeps
- [x] Every other test sleep in the crate is either removed (waiting on an event) or is a deadline-bounded poll for something with no event (another process, the X server); list any left and why in the comment
- [x] Behaviour pinned by the tests is unchanged
- [x] `cargo test -p locate64-gui` is faster than before; report before/after

## Comments
- `desktop::linux_clipboard_round_trip_where_a_display_is_available` (`tests/desktop.rs` ~300) reads back the real desktop clipboard, polling 20 × 100 ms; it is flaky (failed in full runs and 1 of 4 runs alone, 2026-11-30). Decide whether it waits on a clipboard-owner event, gets a longer bounded wait, or moves to the per-OS manual checklist.
- Done (2026-11-30). New `src/clock.rs`: `Clock` (`now`, `real_wait`), `SystemClock`, `ManualClock` (`advance`, `advance_waits_while`, `on_wait`; a wait panics after 10 s of real time with no move). `CheckerConfig.clock`, `SsoFlow.clock` (+ hidden `listener_closed` hook), `UpdateService::with_clock`, `single_instance::acquire_with(dir, msg, Timing)` (default 2 s / 5 s / 10 s / 25 ms), hidden `Latest::spawn_observing` and `ExistenceChecker::running_probes`. Shipped defaults unchanged. `tests/support.rs` has `until(what, cond)` (10 s bound).
- Clipboard test: kept. The flake was most likely the `LinuxPlatform` (clipboard owner) being dropped right after `copy_paths`; it now stays alive until the read-back, which uses `until`. Real-display dependent, so not proven gone.
- Sleeps left: `single_instance` slow-first-instance waits 3 × a 5 ms peer timeout (no event says a timer did not fire); its trickle writes a byte every 5 ms (bounded at 2000); `finish` and `protocol_cli.rs` poll a child's `try_wait` every 20 ms (another process, bounded); the `update_host` stub's `sleep 0.01`; preview `Latest` debounce tests use real 10 / 60 ms debounces (no clock in `Latest`); unit tests in `src/thumbnails/freedesktop.rs` and `src/desktop/linux*.rs` poll a child process via `run_bounded`. `config_watch` / `os_appearance` already take their interval as a parameter.
- Integration binary: 6.60 s → ~4.4 s. What remains is CPU (`preview::end_to_end` ~4 s, `sso_end_to_end` ~1.9 s, `exists::ten_thousand_healthy_paths…` 1.4 s).
