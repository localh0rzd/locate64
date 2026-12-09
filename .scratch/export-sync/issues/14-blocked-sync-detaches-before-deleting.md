# 14: A sync ended by a deletion lets go of the Synced index before deleting its files

**What to build:** `SyncService::end_blocked` (`crates/locate64-gui/src/sync_host.rs`) deletes the Synced index's files (`storage.forget`) and only then calls `detach`. `forget_synced_index` does it the other way round, detach first, because Windows cannot delete a mapped file. Switch the order in `end_blocked` so that the searcher lets go first, and test that the files are gone after a sync running during the deletion ends. On Windows the files may otherwise stay behind.

Found by the logging/05 review (2026-12-09). It is not verified on Windows by a failing test yet. The first step is to write that test, using the existing `sync_http::coordinator` test `a_sync_running_during_the_deletion_does_not_bring_the_index_back` as a starting point.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] `end_blocked` detaches the searcher before deleting the Synced index's files
- [ ] A test shows that after a sync running during the deletion ends, no file of that Synced index remains (on Windows too)
