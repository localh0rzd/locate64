# 13: Admin: Users, passwords, tokens and sessions

**What to build:** Admin-only section (absent for non-Admins): list/create/disable/delete Users, reset a password or generate a one-time sign-in link, list and revoke any User's API tokens and sessions, using existing Admin endpoints (stories 52–54).

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/03`

**Status:** ready-for-agent

- [ ] Non-Admin input never shows the section
- [ ] Each action emits the right Server call and renders scripted responses and errors
