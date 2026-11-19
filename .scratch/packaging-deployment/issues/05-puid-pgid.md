# 05: PUID/PGID privilege drop inside `serve`

**What to build:** When `serve` starts as root on Linux with `PUID`/`PGID` set, fix ownership of `/config` only if needed, then `setgroups`, `setgid`, `setuid` before opening any Root or listening. No-op otherwise (story 20).

**Blocked by:** 04

**Status:** ready-for-agent

- [ ] CI smoke test: files created in `/config` are owned by PUID/PGID
- [ ] The running process is not root (checked via `/proc/1/status` from the host)
- [ ] Without the variables the image runs as `nonroot`
