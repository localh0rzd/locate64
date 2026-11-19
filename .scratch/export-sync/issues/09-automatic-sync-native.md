# 09: Automatic sync on start-up and "Index updated" (native)

**What to build:** A sync coordinator used by the GUI host (stories 10–13): sync marked Databases with "sync automatically" at start-up when the Server is reachable, on SSE "Index updated" for those Databases, and on demand. One sync per Database at a time; progress events go to the search-window model's Source rows.

**Blocked by:** 08; external prerequisite: `.scratch/server/issues/09` (SSE) and `.scratch/search-window/issues/09` (Sources sidebar)

**Status:** ready-for-agent

- [ ] An "Index updated" event for a marked Database triggers exactly one sync; for an unmarked one, none
- [ ] Overlapping triggers coalesce into one running sync plus at most one follow-up
- [ ] Progress and "last synced" reach the model as events
- [ ] Searches use the previous Synced index until the swap
