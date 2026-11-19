# 09: Searching several Databases, `db:` and `source:`

**What to build:** One search across every configured Database by default, merged into one list in the requested order, with each Hit naming its Database. `db:name` restricts to one Database (an unknown name is an error). `source:` is accepted by the parser and means "local" for now, so Queries written for multi-Source clients still parse.

**Blocked by:** 04, 05

**Status:** ready-for-agent

- [ ] Hits from two Databases are merged into one correctly ordered list, each tagged with its Database
- [ ] `db:` restricts to that Database; an unknown name is an error with position
- [ ] `source:local` parses and has no effect locally; other `source:` values are reported as unavailable
- [ ] A never-updated Database among updated ones is reported without blocking Hits from the others
