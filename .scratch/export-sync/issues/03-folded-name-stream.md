# 03: Separate Folded-name stream and skipping it

**What to build:** When the Database has a Transform, the Export writer emits the Folded names as a second stream with its own Chunk list (stories 22–25). A Synced index can be assembled with or without it. Without it, the Synced index has no Folded-name column, Queries on it behave as `fold:off`, no Transform is needed at query time, and the Source carries a "Folded names not synced" flag for the search window.

**Blocked by:** 01; external prerequisite: `.scratch/local-index-core/issues/07` (Transforms and Folded names)

**Status:** ready-for-agent

- [ ] With the stream, accent-folded matches work on the Synced index exactly as on the filtered view
- [ ] Without the stream, the same Query behaves as `fold:off` and the Source flag is set
- [ ] A Database without a Transform has no Folded-name stream in its Chunk list
