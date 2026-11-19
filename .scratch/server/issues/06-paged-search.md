# 06: Paged Server search: sorting, result ids, expiry, cap and completeness

**What to build:** The full paged mode of Server search (stories 49–56, 62–63). Requests take a Query, an optional list of Databases (default: all visible), and a sort (Ranked order or column + direction). The Server sorts all Hits with the core comparator and returns pages of 1,000 with a total and a result id. Later pages are fetched by result id and offset; the result is pinned to its Index versions and kept for a short TTL, after which (or after eviction) the response is a distinct "result expired" error. Results are capped (configurable, default 1M) and every result states complete / capped. Query errors return the shared error shape with position.

**Blocked by:** 04

**Status:** ready-for-agent

- [ ] Ranked order and each column sort match local search on the same fixture
- [ ] Pages of 1,000 with a correct total; page N is consistent with page 1
- [ ] After an Update, old result ids still serve their pinned pages until the TTL, then return "result expired"
- [ ] Multiple Databases merge into one ordered result
- [ ] A low configured cap returns the capped flag and "1M+"-style totals; otherwise the result is marked complete
- [ ] A malformed Query returns a structured error with position
