# 07: Confirmations and small forms as dialogs

**What to build:** Replace every inline question and inline form in Settings and the search window with a modal dialog built on Slint's `Dialog` (platform button order): delete or remove a Database, Server, User, Root, Synced index or Index; revoke a token; end a session; stop an Update; trust a new certificate; the external-config conflict choice; Reset password; Add User. The destructive button names its action ("Delete User"). The rows' model state (`delete-confirm`, `reset`, `asking`, `pending-removal` …) drives the dialog instead of an inline row. See spec, Dialogs and confirmations.

**Blocked by:** 06

**Status:** ready-for-agent

- [ ] No inline confirmation or inline form remains (grep the `.slint` for the old kinds)
- [ ] Esc / Cancel keeps; the action button acts; focus returns to the row that asked
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
