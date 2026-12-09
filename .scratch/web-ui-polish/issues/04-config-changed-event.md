# 04: The UI follows changes to the Server's state live

**What to build:** The Server sends a new SSE event `config_changed` on `/api/v1/events` after any change to Databases, Users, Access rules, Web links or Server settings, with `{ "part": "databases" | "users" | "access" | "web_links" | "settings" }` (plus `database` when it concerns one). It goes to every connected client that can see that part, whoever made the change (another tab, another Admin, the CLI, the desktop GUI). The web UI and the desktop GUI refetch only that part: the search window's Sources sidebar and the Settings lists. A new Database shows in both at once, without a reload; a removed one disappears (and is unchecked). See spec, Live Server state.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Server tests: each kind of change emits one `config_changed` with the right `part`; a User who cannot see a Database does not get events about it
- [ ] Adding a folder with the wizard shows the new Database in the sidebar and in Settings with no reload (web), and in the desktop GUI connected to the same Server
- [ ] A Database removed in another tab disappears from the sidebar; its Hits go away
- [ ] `resync` after a reconnect still refetches everything
