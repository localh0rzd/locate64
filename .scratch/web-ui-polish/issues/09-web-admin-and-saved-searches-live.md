# 09: Web: Admin rights and account Saved searches follow changes live

**What to build:** The web UI applies `config_changed` (04) parts `users` and `settings` beyond the Sources: when the viewer is made Admin or loses it, the Server administration pages and Admin-only actions appear or go without a reload (`checkSession` today compares only the principal; `ServerAdminChanged` is sent only at start); account Saved searches are refetched when they change in another tab or client. Found while specifying native-ui-overhaul (see its spec, Relation to web-ui-polish).

**Blocked by:** 04

**Status:** done

- [x] Web tests: Admin granted in another tab → Admin pages appear; revoked → they go and an open Admin page closes with a note
- [x] A Saved search added in another tab shows without a reload

## Comments

- 2026-12-10, orchestrator: done. New `config_changed` part `saved_searches` (to the owner); the search-window model turns it into `LoadAccountSavedSearches` (never for the Guest), on web and desktop; a failed re-read keeps the list. Settings takes `ServerAdminChanged`, closes an open Admin page and its folder wizard with a note (`NotifyAdminLost`, only while the dialog is open). Note: the Server has no way to change a User's Admin flag today (only the built-in `admin` is Admin), so the live Admin path is defensive; it runs on window focus/visibility, stream reopen and `users` events.
