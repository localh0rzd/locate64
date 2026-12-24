# 13: A Server that is down when the GUI starts keeps its Synced indexes (native)

**What to build:** When a signed-in Server does not answer while the GUI starts, its Databases marked for syncing still become Sources: shown in the sidebar as unreachable with "last synced", and searched through their stored Synced index. Today `ServerSearcher::discover` drops the Server, so neither happens.

**Blocked by:** 09

**Status:** done

**What the specs say:** export-sync stories 2 (searchable while the Server is unreachable) and 3 ("last synced" shown for every Synced index); search-window stories 43, 51 and 87. None limits this to a Server that went down after start-up. Story 11 (sync at start-up) applies only "when the Server is reachable".

## Design

- `discover` (`crates/locate64-gui/src/server.rs`) sees three outcomes for a signed-in Server:
  - 200 with a JSON array: as today.
  - No answer (transport error), a 5xx, or a 200 whose body is not a JSON array (a captive portal, a broken body): unreachable. The Server is kept as a connection, and each Database in its `ServerDef::synced` becomes a Source with the same id as when it is listed. The Server's other Databases are unknown and stay out.
  - Any other answer, such as 401 or 403: the Server did answer and refused. As today, no Sources and no connection, so a refused User's Synced index is not searched (in the spirit of export-sync story 42; no spec covers a refusal at start-up).
- An unreachable Server without Databases marked for syncing adds no Sources. (Changed 2026-12-24: it is shown in the sidebar as unreachable, `ServerUnreachable`; it used to be missing as if never configured.)
- The searcher tells the host which Sources are unreachable, as `SourceHealthChanged { health: Unreachable }` events. Core needs no change: `SearchWindow` already has the event and the fallback.
- `SyncService` is made for such a Server too: stored indexes are loaded and `restored_events` sent. `start_up()` is not called for it (story 11).
- The loop in `start_sync_services` (`main.rs`) that decides this moves to the library crate, so that headless tests cover it. `main.rs` keeps the Slint parts (event loop hop, timer).
- The other users of `connections()` and `server_urls()` now see the unreachable Server as well. The Update watcher then reconnects by itself when it returns. Loading its account Saved searches fails quietly, as any failing Server does. Update the doc comments that say "reachable at start-up".
- Do not touch `crates/locate64-gui/ui/main.slint`: another session is editing it.

## Acceptance

- [x] A Server with no answer at start-up: its marked Databases are Sources, with their usual ids, and the view shows them and their group as unreachable with the last-synced age, before any search
- [x] A search then returns the Hits of the stored Synced index, with the warning that gives its age
- [x] No sync is started for it at start-up; a reachable Server's automatic Databases still sync
- [x] When the Server answers again, the next search uses it and the row becomes reachable
- [x] A 5xx counts as unreachable; a 401 or 403 adds no Sources; an unreachable Server with nothing marked adds none; a signed-out Server is not contacted
- [x] Reachable and unreachable Servers together: the Sources of each are right and in config order
- [x] Full workspace tests, clippy with `-D warnings` and `cargo fmt --check` pass

## Out of scope

- Syncing as soon as a Server that was down at start-up returns (today: the next "Index updated", or a restart).
- Listing the Databases not marked for syncing of a Server that returns (needs a restart, as before).

## Comments
Implemented 2026-12-03, reviewed four times.

- **How a Source becomes reachable again.** Core leaves a Source on its Synced index until the host sends `SourceHealthChanged { Reachable }`. The Update watcher now supplies it: `Announcement::health_events` gives it for `Admin` (`/user` returned 200) and for the new `Announcement::Answered` (the first line of an event stream, and each keepalive comment). So a Source that failed a search while the stream stayed open also recovers, at the next keepalive (about 15 s).
- **No needless renders.** Each dispatched event renders the whole window again, which would lose text being typed in a chip editor. `views::needed_health_events` therefore drops "reachable" events for Sources already shown as reachable, on the UI thread.
- **Accepted.** A Server whose `/user` answers while its searches and `/events` always fail is retried about every 5 s. A Server whose searches fail while its stream lives is retried at each keepalive. Each failed retry clears that Source's Hits for one render (existing core behaviour), so the list can blink, and can jump to the top if no other Source has Hits.
- **Follow-up, not done.** A token revoked while the Server was down (401 on return) leaves the Synced index searchable until a restart. The same gap exists for a Server that goes down after start-up. The specs do not settle this: story 42 deletes a Synced index on the next sync attempt after access is withdrawn (403/404), and says nothing about a 401.
- **Possibly flaky.** `server::http_stream::cancelling_closes_a_real_connection_that_has_gone_silent` failed once in an earlier full run, and passed alone and in later runs. Not investigated.
- **Checks.** Full workspace tests, clippy with `-D warnings` and `cargo fmt --check` exit 0, run with the uncommitted popup work of search-window/22 in the same tree. The recovery test was seen failing (11 s, by timeout) with `Answered` switched off. Headless only: the real window was not tried against a stopped Server.
