# 02: Prefactor: stop sources and the log sink in `serve`

**What to build:** No change in behaviour. `serve` waits for "stop requested" from a pluggable set of sources (Ctrl-C everywhere, SIGTERM on Unix today) instead of a per-platform function, so that ticket 06 can add the Service Control Manager's stop and shutdown requests as one more source. The Server's operational log (the setup token, listening address, shutdown messages) goes through one sink that defaults to stderr and can be pointed at a file. This makes ticket 06 a small change.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] `serve` still shuts down gracefully on Ctrl-C and (Unix) SIGTERM; existing tests pass unchanged
- [ ] A test triggers a stop through an injected source and sees the graceful shutdown
- [ ] A test points the log sink at a file and finds the setup-token line there, not on stderr
- [ ] With the default sink, output on stderr is unchanged
