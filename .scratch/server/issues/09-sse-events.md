# 09: SSE: "Index updated" and Update progress

**What to build:** An SSE endpoint (stories 67–71) fed by an in-process event bus. It sends "Index updated" (Database, new Index version) and Update progress (started, progress, finished, failed) only for Databases the subscriber can see, with event IDs, a short replay buffer for `Last-Event-ID` (or a "resync" event when the gap is too large), and periodic keepalives.

**Blocked by:** 04, 08

**Status:** ready-for-agent

- [ ] An Update produces progress events and then "Index updated" with the new Index version
- [ ] A User who can't see a Database receives none of its events
- [ ] Reconnecting with `Last-Event-ID` replays missed events; a gap beyond the buffer produces a resync event
- [ ] Keepalives arrive at the configured interval (clock-driven)

## Comments

- From server/08: the Update runner (`updates.rs`, `run_update`) records results but publishes no progress or "Index updated" events yet; hook the event bus in there. `update_state` can be `queued`/`running`/`failed`.
