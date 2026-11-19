# 14: Admin: Access rules, subtree picker and Rule-set preview

**What to build:** Per-Database Access-rule editor (allow/deny, `metadata`/`content`, subtree or whole Database); subtree picker browsing the Database via the search API (`type:dir path:<prefix>`) as the Admin; effective Rule-set preview ("what does Alice see?") as a small tree; overlapping rules explained with "deny wins" (stories 55–58).

**Blocked by:** 13; external prerequisite: `.scratch/server/issues/04`

**Status:** ready-for-agent

- [ ] Picker issues the directory searches and lists children
- [ ] Rule CRUD emits the right calls; the preview renders from a scripted response
- [ ] A deny inside an allow is annotated
