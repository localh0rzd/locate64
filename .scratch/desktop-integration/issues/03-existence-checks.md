# 03: Non-blocking existence checks for remapped paths

**What to build:** `exists(paths, timeout)` on a worker pool with a per-path timeout (default 500 ms) and a short-lived cache per remapped prefix, so an unreachable share is detected once and file actions stay disabled without blocking the UI (stories 7–8).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] A hanging fake filesystem returns "unreachable" at the timeout without blocking other checks
- [ ] Later checks under the same unreachable prefix answer from the cache
- [ ] Results reach the model as existence events

## Comments

**From search-window/11:** the model sends `CheckPathsExist { paths: Vec<String> }` (one batch per event) and expects `PathsChecked { results: Vec<(String, PathState)> }` with `Exists`, `Missing` or `Unreachable` (a timed-out check is `Unreachable`; the model shows `action-disabled-path-unreachable`). The paths include local Hits' as-indexed paths, not only remapped paths of Server Hits. A batch can be as large as the selection (Ctrl+A on 10,000 Hits). The model keeps answers only for the current search and selection and asks again after a selection event for any path without a confirmed `Exists`, so short-lived caching (and the unreachable-prefix cache) is the host's job.
