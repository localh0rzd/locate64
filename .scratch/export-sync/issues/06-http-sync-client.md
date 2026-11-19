# 06: HTTP sync client end to end, including Rule-set changes

**What to build:** HTTP implementations of the Chunk-list source and Chunk fetcher (shared by native clients; the wasm build reuses the same logic with `fetch`), and the end-to-end path against the in-process Server (stories 42–43). Access withdrawn (403/404 on the Chunk list) deletes the Synced index; a narrowed Rule set replaces it and drops unreferenced Chunks.

**Blocked by:** 04, 05

**Status:** ready-for-agent

- [ ] Synced index Hits equal Server search Hits for the same User, Query and Index version
- [ ] After an Update, a re-sync fetches only changed Chunks (counted via HTTP requests); unchanged gets a 304
- [ ] Narrowing a User's rules then syncing removes the hidden Entries and their Chunks from the client store
- [ ] Withdrawing access deletes the Synced index on the next sync attempt
- [ ] A stopped Server leaves the Synced index searchable with its "last synced"
