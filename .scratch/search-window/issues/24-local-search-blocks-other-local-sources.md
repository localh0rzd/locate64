# 24: One Worker serves every locally searched Source: a load or re-sync blocks the others

**What to build:** Keep a locally searched Source answering while another one loads or re-syncs. Found in the review of search-window/20.

**Blocked by:** search-window/20

**Status:** done

The web Worker (export-sync/10) is synchronous: it handles one request at a time. While one Database loads its Synced index (`Index::load`, 12-13 s at 10M Entries) or is assembled after a re-sync, a Query on every other Source that already searches locally waits behind it, with no Server fallback. Server search of Sources that are not local, and the page itself, stay responsive; the waiting Sources just show no Hits until the Worker is free.

Options for triage:

- A Server fallback after a timeout, decided in the core model (a Local search that has not answered within some time is run on the Server for that Source, and its late local answer is dropped). Cheap, but a Source with a huge Index may flip between paths.
- A second Worker (or one per Source, up to a limit), so a load blocks only its own Source. Costs memory per loaded Index and needs the Chunk store locks and the wipe channel to work across Workers (they already do across tabs).
- Both: the fallback first, the second Worker if it proves too slow.

Questions: what timeout is acceptable for "as you type" (100-300 ms is the benchmark for substring and glob), and whether the fallback should apply to a first Query after a restore only.

## Comments

- 2026-12-05, triage (maintainer decisions): **Server while busy.** While the Worker is loading a Synced index or assembling one after a re-sync, a Query on any other locally searched Source runs on the Server for that Source instead of queueing behind the Worker. No timer: the switch follows the Worker's busy state, so a Source doesn't flip paths on a slow query. The decision lives in the core model (the host reports the Worker's busy/free state as an event; the model picks the path per Source), so the GUI and the web app share it. The Source that is itself loading already falls back to the Server today and is unchanged. A second Worker is out of scope (revisit only if this proves too slow).

Acceptance criteria:
- [x] Core model test: while the Worker reports busy with Source A, a Query on locally searched Source B is sent to the Server for B; once it reports free, B searches locally again
- [x] A local answer that arrives for a Query already sent to the Server is dropped (no double Hits)
- [x] Web host: the Worker client reports busy at the start of a load or assembly and free when it ends (test with the fake `WorkerLike`)
- [x] A Source with no Server reachable while the Worker is busy waits as today (no error)

- 2026-12-05, orchestrator: done, after three review rounds.
  - **Core events.** The model takes `SearchWindowEvent::LocalEngineBusy { source }` and `LocalEngineFree { source }`, kept as a multiset; an unmatched Free is ignored. While any other Source keeps the Worker busy, a locally searched Source takes the Server path.
  - **Path per search.** Each Source records the path its search started on (`held_path`, which drives the Hit count and the cap) and whether a search for the current generation answered or is running (`searched_for_generation`, which drives `pending()` and `start_server`).
  - **A busy or free report re-searches only Sources that have no answer or search running for this Query.** It moves an in-flight local search to the Server, unless the Source falls back to its Synced index; that one waits as today. Busy then Free before the Server pause keeps the original local search rather than sending it twice. The late local answer for a moved search is dropped by `awaits_local`. Already answered Sources are never searched again, by the pause, by Enter or by a report.
  - **Web host.** The Worker posts `busy` and `free` around `engine.restore` and `session.finish` (try/finally). `LocalClient.onBusy` replays the current busy state to late listeners, and frees all when the Worker dies. `LocalSearch` sends the events.
  - **GUI host.** Unchanged: it has no Worker and never sets `Platform::local_search`.
  - **Tests.** New core tests cover the criteria and the review's orderings:
    - busy between QueryChanged and the debounce;
    - free between the debounce and the Server pause;
    - the pause or Enter while busy, with an answered Source;
    - busy then free with a local search in flight;
    - an unreachable Source;
    - the Server's `total` kept after Free;
    - the status during busy.

    The web tests cover service, client, controller and the error path.
  - **Results.** `cargo test -p locate64-core -p locate64-wasm -p locate64-gui`, workspace clippy `-D warnings`, `cargo fmt --check` and `npm run check` pass. Web vitest: 447 of 448 pass. The one failure, `render.test.ts` "types a letter into the Query when the page's focus is on a toolbar button", fails on 2a047f8 too (3 of 3 runs on this machine) and is not caused by this change.
