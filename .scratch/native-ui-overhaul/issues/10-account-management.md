# 10: Users, sessions and tokens: compact lists and dialogs

**What to build:** Server administration → Users becomes a boxed list: one row per User with name, badges (Admin, Disabled) and last sign-in if the Server's Users API already reports it (if not, leave it out and note it under Comments; no Server change here). Reset password, Disable / Enable, Delete and "Sessions and tokens…" go in the row's "⋯" menu; "Add User…" opens 07's dialog. "Sessions and tokens…" opens a dialog listing that User's tokens and sessions (Revoke / End with confirmation) and the "Sign-in link" action; the all-Users "Tokens and sessions" section goes away. See spec, Account management.

**Blocked by:** 07

**Status:** done

- [x] `tests/settings_users_rows.rs` and the token/session tests pass against the new model
- [x] The Admin cannot disable or delete themselves (unchanged rule, still enforced in the menu)
- [x] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping

## Comments

- 2026-12-14, orchestrator: built; one review with all its findings fixed (the fixes checked by tests and on screen, not reviewed again). Last sign-in is left out: the Users API does not report it (`UserInfo` has the name, is_admin and disabled). Hand check passed against a running Server, light and dark, default and minimum size: badges, row menus (the Admin has no Disable or Delete), the dialog with no, few and many entries, Revoke by keyboard and mouse, the keyboard after the last token is gone, Esc and the focus back on the row, the sign-in link dialog. Not checked on screen: the dialog closing when another page is opened from the search window (tests cover it). Done.
