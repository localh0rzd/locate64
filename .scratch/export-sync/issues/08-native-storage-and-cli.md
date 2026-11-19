# 08: Native client storage and `locate64 remote sync`

**What to build:** The native Chunk store and Synced-index state under the platform cache directory, one Chunk store per Server identity (base URL + certificate fingerprint) and per (User, Database) state (stories 4–9, 52–55). Synced Databases and their options ("include Folded names", "sync automatically") are config keys under each Server in the client TOML. `locate64 remote sync [db…]` syncs listed or all marked Databases, prints Chunks/bytes fetched and reused, exits non-zero on any failure; `--forget db` deletes a Synced index. `locate64 search` includes Synced indexes as Sources, selectable by `source:` and `db:`.

**Blocked by:** 06; external prerequisite: `.scratch/server/issues/14` (remote login)

**Status:** ready-for-agent

- [ ] Two Servers or two Users never share state; two Databases on one Server share Chunks
- [ ] `remote sync` output counts and exit codes are correct; a second run reports everything reused
- [ ] `search` returns Hits from a Synced index while the Server is stopped
- [ ] `--forget` removes the Synced index and its now-unreferenced Chunks
