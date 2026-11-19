# 01: Core Export round trip (fixture tree → Export → Chunks → Synced index → Hits)

**What to build:** The walking skeleton of `../spec.md` in `locate64-core`. From a fixture tree and a Rule set, the Export writer produces the main stream (Entries in stable path order, positional parents, sizes, timestamps, type, flags, name blob, header with Export format version, Index version, Transform ID and Entry count; never Folder size). A first chunker splits it, a Chunk list describes it, an in-memory Chunk store holds the Chunks, and an assemble step rebuilds the stream and loads it through the existing Index reader as a Synced-index Source. This sets the test pattern for the whole spec: fixture tree + Rule set → Export → Chunks → Synced index → Query → Hits.

**Blocked by:** None; external prerequisite: `.scratch/local-index-core/` issues 01 and 04 and core Rule-set filtering (`.scratch/folder-size/issues/04`)

**Status:** ready-for-agent

- [ ] Hits on the Synced index equal Hits on the Rule-set filtered view for the same Queries (Ranked order and column sorts)
- [ ] Folder size and Entry counts are derived on load and match the filtered view; they are not in the Export bytes
- [ ] For a restricted Rule set, no hidden name or ancestor appears in any Chunk's bytes
- [ ] A Synced index is searchable through the same engine as a local Database, with its own Source identity
