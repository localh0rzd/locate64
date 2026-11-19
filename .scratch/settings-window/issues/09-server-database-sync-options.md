# 09: Per-Server Database sync options

**What to build:** For each signed-in Server, list its Databases with Export size and toggles "keep a Synced index", "include Folded names" (only when a Folded-name stream exists) and "sync automatically", writing the export-sync config keys (story 36).

**Blocked by:** 06; external prerequisite: `.scratch/export-sync/issues/08`

**Status:** ready-for-agent

- [ ] Toggles write the expected config keys
- [ ] "Include Folded names" is hidden for Databases without a Transform
- [ ] Turning off "keep a Synced index" offers to delete it
