# 09: Server search returns Folder size from the User's Rule-set view

**What to build:** Directory Hits in `/api/v1` search responses, both paged and NDJSON streaming, carry Folder size and Entry count alongside size. They are computed from the requesting User's Rule-set view, never from the unfiltered Index, so Server search and Local search of the same Export agree.

**Blocked by:** 04 (Rule-set views only add up what the viewer can see); external prerequisite: the `/api/v1` Server search API (paged and Streaming mode) must exist

**Status:** ready-for-agent

- [ ] Paged search responses include Folder size and Entry count for directory Hits
- [ ] NDJSON Streaming mode Hits include the same fields as they stream
- [ ] A restricted User's totals match what they'd see after syncing their Export, and never include hidden content
- [ ] `type:dir size:` Queries on the Server use the User's Rule-set totals
