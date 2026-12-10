# 09: Add Server dialog: Connect first, then the Server's offers

**What to build:** "Add Server…" (below the Servers list) opens a dialog. Step one: the URL and a **Connect** button (Return presses it). Connect asks the Server what it offers, with a spinner; step two shows exactly what is offered (password form, "Sign in with SSO", "Continue as guest") or why it cannot be reached, with "Back" to change the URL. Certificate trust (07's dialog) comes up from Connect when needed. "Sign in" on a guest Server row opens the dialog at step two for that URL. Nothing is looked up when a field loses focus. See spec, Signing in to a Server.

**Blocked by:** 07

**Status:** ready-for-agent

- [ ] Core tests: no lookup on focus change; Connect looks up; each combination of offers shows exactly those options
- [ ] Return in the URL field connects; Return in Password signs in
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
