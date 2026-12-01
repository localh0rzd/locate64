# 08: Server administration settles a Database row after a fast Update

**What to build:** When a Server Update ends, Server administration (GUI and web, shared core model `settings_window/server_databases.rs`) shows the Database row as idle and shows the new Update in its history, without the Admin clicking Reload.

Found while checking global-exclusions/07 in the web app. A small Database's Update finishes in a few milliseconds, so the SSE `update_finished` reaches the client before the 202 reply to "Update now". When the reply arrives, `AdminOutcome::UpdateStarted` sets the row's stored status to Queued, after `ServerUpdateFinished` has already set the control back to idle. The row then keeps showing "Update queued" (`ui-admin-db-state-Queued`). Because the control is idle, no status poll runs. `ServerUpdateFinished` also never asks for the history, so the new record appears only after Reload.

**Blocked by:** none

**Status:** done

- [x] After `ServerUpdateFinished`, the model asks the Server for the status and the Database's history
- [x] An `UpdateStarted` reply that arrives after the Update has ended does not leave the row showing Queued
- [x] Core tests cover both orders: the finish event before the reply and after it

## Comments

Core: `DatabasesState::finish_update` (server_databases.rs) settles the control, marks a stored Queued/Running status Idle and returns `(notify, calls)`: `History` for the Database, then `Status`. History is skipped only when the entry's `history_asked_for_end` marker is set, i.e. a Status reply already saw the Update end and asked for it; the marker is cleared by the finish, and whenever a new Update is seen (trigger, Status Queued/Running, a detail). An `UpdateStarted` reply that finds the control idle stores Idle instead of Queued and follows with `Status`. The second `Status` (finish before the reply) is deliberate: it heals a status read answered before the Server queued the Update. Web: `statusInFlight` in `settings-host.ts` is a per-server counter, so overlapping Status calls do not clear the flag early. Core tests cover finish before and after the reply, a poll seeing the end first (one History), a scheduled Update with the row idle, and the Status-before-reply race. Core, GUI and web tests pass.
- Done (2026-12-01): checked by eye in the web app against a local Server. Two fast "Update now" runs each left the row "Idle, last updated …", and the history count went 1 → 2 without Reload.
