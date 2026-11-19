# 10: Remap rules section

**What to build:** Ordered list of Remap rules per Server (prefix → target), add/edit/delete, reorder by drag or keyboard with "first match wins" stated; "test a path" using the same remap function as the search-window model; Windows separator conversion for `\\host\share` and `X:\` targets; import suggested rules with per-rule choice; native warns when a target doesn't exist (existence-check command); storage is TOML natively and a web-storage command on the web (stories 39–45).

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/05` (suggested Remap rules)

**Status:** ready-for-agent

- [ ] Reordering changes which rule "test a path" reports
- [ ] Separator conversion matches the search-window model's output
- [ ] Import lets the user pick a subset
- [ ] Web input routes storage through the web-storage command, not config
