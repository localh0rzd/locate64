# 12: OIDC sign-in

**What to build:** Optional OIDC sign-in (story 23, 26): authorization-code flow with PKCE against a configured provider, mapping the subject (or a configured claim) to a locate64 User, with optional auto-creation. The resulting session is the same cookie session as built-in sign-in. Tested against a stub OIDC provider running in the test.

**Blocked by:** 03

**Status:** ready-for-agent

- [ ] A full sign-in against the stub provider yields a working session
- [ ] State/nonce mismatches and invalid tokens are rejected
- [ ] Mapping to an existing User works; auto-creation follows the setting
- [ ] OIDC Users are subject to their Access rules
