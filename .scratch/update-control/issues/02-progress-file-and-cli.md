# 02: Progress file, stop request and CLI progress

**What to build:** ADR-0012. Every local Update writes `<db>.progress` (snapshot from 01 plus `pid`, `trigger`, `started_by_hand`, `previous_entries`) in the per-user runtime directory (`$XDG_RUNTIME_DIR/locate64`; per-user temp dir on macOS/Windows; data dir as fallback), overwritten in place at most once a second and removed at the end. It polls `<db>.stop` once a second and cancels when present. A progress file whose Database lock is not held is debris: readers ignore it and delete it. Put the read side (list running local Updates, request stop) in core so the GUI host reuses it. CLI: `locate64 update` shows one live progress line on stderr when it is a terminal and reports "cancelled" with exit code 130; `locate64 update --stop <db>…` requests a stop and waits up to ~10 s for the lock, or says "not running". See stories 11, 19, 20.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] The progress file appears during an Update with the listed fields and is gone afterwards (temp runtime dir in tests)
- [ ] A stop file cancels the Update within about a second, and is removed
- [ ] A progress file without a held lock is ignored and deleted by the reader
- [ ] `--stop` on a running Update stops it; on an idle Database prints "not running"
- [ ] No progress line when stderr is not a terminal
