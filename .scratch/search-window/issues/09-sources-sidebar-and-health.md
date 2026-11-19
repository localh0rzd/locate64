# 09: Sources sidebar, toggling and Source health

**What to build:** The view state includes the sidebar: each Server with its Databases and the local Databases, each row with checkbox, health, "last synced" and Update progress. Unchecking a Source removes its Hits at once; checking it re-runs the search for that Source. An "Index updated" event refreshes that Database's Hits. An unreachable Source keeps other Sources' Hits, falls back to its Synced index if there is one, and raises a status-bar warning such as "1 Source unreachable — showing Synced index from 2 h ago", mirrored as a sidebar icon. Ctrl+B collapses the sidebar.

**Blocked by:** 06

**Status:** ready-for-agent

- [ ] Sidebar rows show checked state, health, last synced and Update progress
- [ ] Unchecking removes that Source's Hits; checking emits a search for it only
- [ ] "Index updated" triggers a refresh for that Database
- [ ] A failing Source leaves other Hits in place and produces a warning in status bar and sidebar
- [ ] Synced-index fallback shows its "last synced" age in the warning
- [ ] Sidebar collapsed state is part of the view state (Ctrl+B)
