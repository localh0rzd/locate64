# 03: Non-blocking existence checks for remapped paths

**What to build:** `exists(paths, timeout)` on a worker pool with a per-path timeout (default 500 ms) and a short-lived cache per remapped prefix, so an unreachable share is detected once and file actions stay disabled without blocking the UI (stories 7–8).

**Blocked by:** 01

**Status:** done

- [x] A hanging fake filesystem returns "unreachable" at the timeout without blocking other checks
- [x] Later checks under the same unreachable prefix answer from the cache
- [x] Results reach the model as existence events

## Comments

**From search-window/11:** the model sends `CheckPathsExist { paths: Vec<String> }` (one batch per event) and expects `PathsChecked { results: Vec<(String, PathState)> }` with `Exists`, `Missing` or `Unreachable` (a timed-out check is `Unreachable`; the model shows `action-disabled-path-unreachable`). The paths include local Hits' as-indexed paths, not only remapped paths of Server Hits. A batch can be as large as the selection (Ctrl+A on 10,000 Hits). The model keeps answers only for the current search and selection and asks again after a selection event for any path without a confirmed `Exists`, so short-lived caching (and the unreachable-prefix cache) is the host's job.

**From desktop-integration/03 (implemented):** `locate64_gui::exists` (`crates/locate64-gui/src/exists.rs`, tests in `tests/exists.rs`).
- **Deviation from the spec's trait call:** `exists` is not a method on `DesktopPlatform`. It is a separate `ExistenceChecker` beside it, over an injectable `FsProbe`, with the timeout in `CheckerConfig` (default 500 ms). Reason: it needs state shared across batches (key marks, hung-probe accounting) that the stateless platform trait does not hold.
- **Wiring:** `Checks` (host side of `CheckPathsExist`) runs one thread that drains queued batches, probes shared paths once (`answer_batches`) and delivers one `PathsChecked` per batch; `main.rs` hands the events to the model through `invoke_from_event_loop`. `Checks::check` answers `Unreachable` at once if that thread is gone. Stale answers are not filtered: the model ignores them.
- **Key rule:** a key is the mount or share a path lives on. On Linux it is the longest mount point from `/proc/self/mountinfo` (re-read each batch) containing the path, so an sshfs mount under `~` does not share fate with the rest of `~`. Paths on the root mount, and all paths on other OSes, use the textual rule `prefix_of`: UNC `\\server\share` (also `\\?\UNC\...`; only a leading backslash pair is UNC), drive `X:`, `/run/media/<u>/<label>`, `/media/<u>/<label>`, else the first two Unix components.
- **Marks and TTL:** a key is an OS mount or share, not a Root. Only a probe still running at its timeout marks its key `Unreachable`; a stat that fails in time marks nothing. At most one hung probe per key: a key with a hung probe answers `Unreachable` and is not re-probed until that probe returns, however many TTLs pass. A late success clears the mark; a late failure (EIO) keeps it for `ttl` (10 s) counted from the failure.
- **Known and unknown keys:** a key one of whose probes has returned in time stays known until it hangs (no expiry). Known keys run up to 4 probes at once and are always admitted when a worker is free; unknown keys get one at a time. A known key that dies mid-batch leaves up to 4 hung threads (its in-flight probes are given up together).
- **Bounds:** at most `workers` (8) non-hung probes at once; nothing is queued, so a deadline counts from the probe's start. Hung threads are cheap (blocked in the OS); `max_hung` (64) is a safety valve only: with that many hung, probes on unknown keys are not started (uncached `Unreachable`, asked again on the next selection event). The remaining limit: more than 64 simultaneously dead mounts starve never-seen keys; known keys still work. Keys take turns, so a key at its cap does not hold up the others.
- **Gaps:** mount detection is textual only on non-Linux (no `getmntinfo` / `GetVolumeInformation` yet); real hangs are tested only with the fake probe; macOS `/Volumes/<name>` is covered by the two-component rule.
