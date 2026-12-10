# 04: The UI follows changes to the Server's state live

**What to build:** The Server sends a new SSE event `config_changed` on `/api/v1/events` after any change to Databases, Users, Access rules, Web links or Server settings, with `{ "part": "databases" | "users" | "access" | "web_links" | "settings" }` (plus `database` when it concerns one). It goes to every connected client that can see that part, whoever made the change (another tab, another Admin, the CLI, the desktop GUI). The web UI and the desktop GUI refetch only that part: the search window's Sources sidebar and the Settings lists. A new Database shows in both at once, without a reload; a removed one disappears (and is unchecked). See spec, Live Server state.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Server tests: each kind of change emits one `config_changed` with the right `part`; a User who cannot see a Database does not get events about it
- [ ] Adding a folder with the wizard shows the new Database in the sidebar and in Settings with no reload (web), and in the desktop GUI connected to the same Server
- [ ] A Database removed in another tab disappears from the sidebar; its Hits go away
- [ ] `resync` after a reconnect still refetches everything

- 2026-12-10, orchestrator: built. Server: `config_changed { part }` on the SSE stream (users, rules, databases, exclusions, web_links) after every mutating route, sent only to clients that can see that part (own Web links to their owner only; trusted-header/OIDC first sign-in sends `users` to Admins). Core: `SearchWindowEvent::ServerDatabasesChanged { guest, … }` adds new Databases checked and removes gone ones with their Hits; `SettingsWindowEvent::ServerConfigChanged` refetches only that part. Web host forwards it; `resync` still reboots. GUI: Source list behind a lock, refreshed on one serialised worker per Server; `UpdateService` server Sources and health targets kept live, so a later-added Database updates on its Server; `Resync` also refreshes Databases and every Settings part. No OIDC first-sign-in test (no OIDC flow in tests). Browser and desktop hand checks still to do.
