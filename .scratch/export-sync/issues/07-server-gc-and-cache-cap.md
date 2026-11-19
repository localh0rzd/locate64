# 07: Chunk garbage collection, "version gone", Export cache cap and metrics

**What to build:** After each Update, delete Chunks not referenced by any Chunk list of the last N Index versions (default 3) of any Database (stories 46–47, 49–50). Requests for a removed version return a distinct "version gone" error and the sync engine re-requests the current list. The Export cache is LRU-evicted under a configurable byte cap. Export cache bytes/entries, builds, evictions, Chunk store bytes and Chunks served appear in the Admin metrics endpoint and logs.

**Blocked by:** 05; external prerequisite: `.scratch/server/issues/08` and `15`

**Status:** ready-for-agent

- [ ] After N+1 Updates, Chunks used only by the oldest version are gone server-side
- [ ] A client pinned to a removed version gets "version gone" and recovers in one sync
- [ ] A small cap evicts least-recently-used Exports; a later request rebuilds them
- [ ] Metrics report the listed counters
