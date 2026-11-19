# 15: Audit logs and Rule-set cache metrics

**What to build:** Structured logs for sign-ins (success and failure), User and Access-rule changes, and Updates (story 79), plus visibility of the Rule-set view cache (size, entries, evictions) in logs and an Admin-only metrics endpoint, addressing the cache-growth risk in design.md §8.

**Blocked by:** 04, 08

**Status:** ready-for-agent

- [ ] Each audited action emits one structured log record with actor, action, target and outcome
- [ ] Passwords and token values never appear in logs
- [ ] The metrics endpoint reports cache size, entry count and evictions, and is Admin-only
