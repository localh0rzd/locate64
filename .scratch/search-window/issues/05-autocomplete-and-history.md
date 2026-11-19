# 05: Modifier autocomplete and History

**What to build:** While typing, the view state offers modifier autocomplete suggestions. ↓ or Ctrl+H in an empty Query field opens recent History. A Query is appended to History (as a host command) only when it was actually used (Enter, opening a Hit, or a pause that produced results), not for every typed prefix. Choosing a History item runs it.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Typing a partial modifier (e.g. `si`) suggests `size:`; accepting inserts it
- [ ] ↓ / Ctrl+H on an empty field shows recent History
- [ ] Half-typed prefixes are not added to History; used Queries are
- [ ] Selecting a History item sets the Query and runs the search
