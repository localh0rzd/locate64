# 02: OIDC admin group signs in as the Admin

**What to build:** A new setting `LOCATE64_OIDC_ADMIN_GROUP` / `oidc_admin_group` (seed key). When set, an OIDC sign-in whose verified ID token has a `groups` claim (an array of strings) containing exactly that group name signs in as the Admin (`store::ADMIN`), the way Immich's role claim does. This revisits the server/12 decision "an ID token that maps to the name `admin` is refused": the operator configures the provider, so a group assigned there is trusted. A *name* is still never enough.

- Checked in `identify` (`crates/locate64-server/src/oidc.rs`) after the ID token is verified, before the name mapping: membership → the User is the Admin; no `user_claim` lookup, no auto-create for that sign-in. A missing or non-array `groups` claim, or one without the group, falls through to today's mapping unchanged.
- `mapped_name` keeps refusing a token whose mapped name is `admin` (whether the group is set or not).
- Same for the web session and for the native-client handoff (the desktop app then gets an Admin API token through `POST /api/v1/oidc/token`).
- Group names compare exactly (case-sensitive). An empty value counts as unset (as every setting).
- **Audit and log:** the sign-in record and log line say it was the Admin through OIDC and name the group and the token's `sub` (and `preferred_username` if present), so it is clear which provider account it was. No token or secret is logged.
- While `setup_required` is true (the Admin has no password yet) nothing changes: the web UI shows the setup page first.
- The start-up summary line for OIDC mentions the admin group when set.
- `?sign-in=password` keeps working as the fallback.
- Docs: `docs/environment.md` (new row), `docs/deployment.md` OIDC section (the variable, that it needs the provider to put `groups` in the ID token, and the caveat that the Admin's own name still cannot map), `crates/locate64-server/src/seed.rs` doc comment.

**Blocked by:** 01

**Status:** done

- [x] Stub provider token with `groups: ["locate64-admins"]` and the setting `locate64-admins` → session is the Admin (an Admin-only route answers 200), web and native handoff both
- [x] Without the setting, the same token signs in as the mapped User (or is refused as today)
- [x] Token without `groups`, with a non-array `groups`, or with another group → today's mapping; `admin` as mapped name is still refused
- [x] Case differs (`Locate64-Admins`) → not the Admin
- [x] Audit record and log line name the group and `sub`; nothing secret
- [x] Seed key and env variable both read; empty value is unset
- [x] Docs updated as listed

## Comments
- Added in review: an admin-group sign-in is refused with `oidc_setup_required` while the Admin has no password (no way around the setup token, web or native). Removing someone from the group does not end an Admin session or API token they already have (documented).
