# 03: GUI timers run on an injected clock

**What to build:** The GUI crate's tests never sleep to let a TTL, timeout or poll interval pass.

**Blocked by:** 01

**Status:** ready-for-agent

Sleeps in `crates/locate64-gui/tests/`: `exists.rs` (1.7 s past a 1.5 s TTL, and 10–150 ms waits), `single_instance.rs` (a first instance that listens only after 3 s; a peer trickling a byte every 250 ms against `PEER_TIMEOUT` = 2 s), `icons.rs` (50–100 ms), `server.rs` (5–200 ms), `sso.rs`, `desktop.rs`, `protocol_cli.rs`, `update_host.rs` (10–100 ms), `preview.rs`, `settings.rs`. The code reads `Instant::now()` directly (`exists.rs`, `single_instance.rs`) or sleeps on constants (`single_instance.rs` 25 ms, `config_watch.rs`, `desktop/os_appearance.rs`, `thumbnails/freedesktop.rs`).

- [ ] `ExistenceChecker` takes a clock (its `CheckerConfig` or constructor); the TTL and timeout tests move it instead of sleeping
- [ ] `single_instance`'s `PEER_TIMEOUT` / `CONNECT_WAIT` / `ACK_WAIT` become settings the tests pass (the shipped values unchanged), or go through a clock, so the slow-first-instance and trickling-peer tests run in well under a second without fixed sleeps
- [ ] Every other test sleep in the crate is either removed (waiting on an event) or is a deadline-bounded poll for something with no event (another process, the X server); list any left and why in the comment
- [ ] Behaviour pinned by the tests is unchanged
- [ ] `cargo test -p locate64-gui` is faster than before; report before/after

## Comments
- `desktop::linux_clipboard_round_trip_where_a_display_is_available` (`tests/desktop.rs` ~300) reads back the real desktop clipboard, polling 20 × 100 ms; it is flaky (failed in full runs and 1 of 4 runs alone, 2026-11-30). Decide whether it waits on a clipboard-owner event, gets a longer bounded wait, or moves to the per-OS manual checklist.
