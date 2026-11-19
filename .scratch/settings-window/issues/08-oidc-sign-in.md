# 08: OIDC sign-in from native clients

**What to build:** "Sign in with SSO" opens the system browser with a loopback redirect, completes the Server's OIDC flow and mints an API token stored like a password sign-in (story 30).

**Blocked by:** 06; external prerequisite: `.scratch/server/issues/12`

**Status:** ready-for-agent

- [ ] Against a stub OIDC provider and the in-process Server, the flow ends with a stored token
- [ ] Cancelling or timing out leaves no Server entry and shows a reason
