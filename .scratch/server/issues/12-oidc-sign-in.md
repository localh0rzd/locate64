# 12: OIDC sign-in

**What to build:** Optional OIDC sign-in (story 23, 26): authorization-code flow with PKCE against a configured provider, mapping the subject (or a configured claim) to a locate64 User, with optional auto-creation. The resulting session is the same cookie session as built-in sign-in. Tested against a stub OIDC provider running in the test.

**Blocked by:** 03

**Status:** done

- [ ] A full sign-in against the stub provider yields a working session
- [ ] State/nonce mismatches and invalid tokens are rejected
- [ ] Mapping to an existing User works; auto-creation follows the setting
- [ ] OIDC Users are subject to their Access rules

## Comments

- Decision (server/12): an ID token that maps to the name `admin` is refused, so a provider's directory can never hand out the Admin account; the Admin signs in with a password. Header auth (server/11) does not have this rule: a trusted header value `admin` is the Admin. The inconsistency is deliberate (the proxy is operator-controlled, a provider's user names may not be) and may be revisited.
