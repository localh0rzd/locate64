# 08: Server administration settles a Database row after a fast Update

**What to build:** When a Server Update ends, Server administration (GUI and web, shared core model `settings_window/server_databases.rs`) shows the Database row as idle and shows the new Update in its history, without the Admin clicking Reload.

Found while checking global-exclusions/07 in the web app. A small Database's Update finishes in a few milliseconds, so the SSE `update_finished` reaches the client before the 202 reply to "Update now". When the reply arrives, `AdminOutcome::UpdateStarted` sets the row's stored status to Queued, after `ServerUpdateFinished` has already set the control back to idle. The row then keeps showing "Update queued" (`ui-admin-db-state-Queued`). Because the control is idle, no status poll runs. `ServerUpdateFinished` also never asks for the history, so the new record appears only after Reload.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] After `ServerUpdateFinished`, the model asks the Server for the status and the Database's history
- [ ] An `UpdateStarted` reply that arrives after the Update has ended does not leave the row showing Queued
- [ ] Core tests cover both orders: the finish event before the reply and after it

## Comments
