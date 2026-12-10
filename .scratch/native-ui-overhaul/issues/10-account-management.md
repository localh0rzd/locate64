# 10: Users, sessions and tokens: compact lists and dialogs

**What to build:** Server administration → Users becomes a boxed list: one row per User with name, badges (Admin, Disabled) and last sign-in if the Server's Users API already reports it (if not, leave it out and note it under Comments; no Server change here). Reset password, Disable / Enable, Delete and "Sessions and tokens…" go in the row's "⋯" menu; "Add User…" opens 07's dialog. "Sessions and tokens…" opens a dialog listing that User's tokens and sessions (Revoke / End with confirmation) and the "Sign-in link" action; the all-Users "Tokens and sessions" section goes away. See spec, Account management.

**Blocked by:** 07

**Status:** ready-for-agent

- [ ] `tests/settings_users_rows.rs` and the token/session tests pass against the new model
- [ ] The Admin cannot disable or delete themselves (unchanged rule, still enforced in the menu)
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
