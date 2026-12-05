# 24: One Worker serves every locally searched Source: a load or re-sync blocks the others

**What to build:** Keep a locally searched Source answering while another one loads or re-syncs. Found in the review of search-window/20.

**Blocked by:** search-window/20

**Status:** ready-for-agent

The web Worker (export-sync/10) is synchronous: it handles one request at a time. While one Database loads its Synced index (`Index::load`, 12-13 s at 10M Entries) or is assembled after a re-sync, a Query on every other Source that already searches locally waits behind it, with no Server fallback. Server search of Sources that are not local, and the page itself, stay responsive; the waiting Sources just show no Hits until the Worker is free.

Options for triage:

- A Server fallback after a timeout, decided in the core model (a Local search that has not answered within some time is run on the Server for that Source, and its late local answer is dropped). Cheap, but a Source with a huge Index may flip between paths.
- A second Worker (or one per Source, up to a limit), so a load blocks only its own Source. Costs memory per loaded Index and needs the Chunk store locks and the wipe channel to work across Workers (they already do across tabs).
- Both: the fallback first, the second Worker if it proves too slow.

Questions: what timeout is acceptable for "as you type" (100-300 ms is the benchmark for substring and glob), and whether the fallback should apply to a first Query after a restore only.

## Comments

- 2026-12-05, triage (maintainer decisions): **Server while busy.** While the Worker is loading a Synced index or assembling one after a re-sync, a Query on any other locally searched Source runs on the Server for that Source instead of queueing behind the Worker. No timer: the switch follows the Worker's busy state, so a Source doesn't flip paths on a slow query. The decision lives in the core model (the host reports the Worker's busy/free state as an event; the model picks the path per Source), so the GUI and the web app share it. The Source that is itself loading already falls back to the Server today and is unchanged. A second Worker is out of scope (revisit only if this proves too slow).

Acceptance criteria:
- [ ] Core model test: while the Worker reports busy with Source A, a Query on locally searched Source B is sent to the Server for B; once it reports free, B searches locally again
- [ ] A local answer that arrives for a Query already sent to the Server is dropped (no double Hits)
- [ ] Web host: the Worker client reports busy at the start of a load or assembly and free when it ends (test with the fake `WorkerLike`)
- [ ] A Source with no Server reachable while the Worker is busy waits as today (no error)
