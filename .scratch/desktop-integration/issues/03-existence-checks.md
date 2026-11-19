# 03: Non-blocking existence checks for remapped paths

**What to build:** `exists(paths, timeout)` on a worker pool with a per-path timeout (default 500 ms) and a short-lived cache per remapped prefix, so an unreachable share is detected once and file actions stay disabled without blocking the UI (stories 7–8).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] A hanging fake filesystem returns "unreachable" at the timeout without blocking other checks
- [ ] Later checks under the same unreachable prefix answer from the cache
- [ ] Results reach the model as existence events
