# 18: Admin: tokens, sessions and sign-in links

**What to build:** The rest of settings-window/13's Admin Users part: in the Admin section, list and revoke any User's API tokens and sessions, and generate a one-time sign-in link for a User, using the endpoints of server/17 (stories 53 (sign-in link) and 54). The model emits the Server calls and renders scripted responses and errors; the host executes them; the render pass (settings-window/16) gets a pass-scope note.

**Blocked by:** 13; external prerequisite: `.scratch/server/issues/17`

**Status:** ready-for-agent

- [ ] A non-Admin never sees tokens, sessions or sign-in links
- [ ] Each action emits the right Server call and renders scripted responses and errors
- [ ] A sign-in link is shown once, and only after the Server returned it
