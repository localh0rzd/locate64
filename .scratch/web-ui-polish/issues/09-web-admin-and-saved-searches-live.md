# 09: Web: Admin rights and account Saved searches follow changes live

**What to build:** The web UI applies `config_changed` (04) parts `users` and `settings` beyond the Sources: when the viewer is made Admin or loses it, the Server administration pages and Admin-only actions appear or go without a reload (`checkSession` today compares only the principal; `ServerAdminChanged` is sent only at start); account Saved searches are refetched when they change in another tab or client. Found while specifying native-ui-overhaul (see its spec, Relation to web-ui-polish).

**Blocked by:** 04

**Status:** ready-for-agent

- [ ] Web tests: Admin granted in another tab → Admin pages appear; revoked → they go and an open Admin page closes with a note
- [ ] A Saved search added in another tab shows without a reload
