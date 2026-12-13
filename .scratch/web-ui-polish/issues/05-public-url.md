# 05: Public URL setting

**What to build:** A Server-wide **Public URL** (ADR 0017): the complete address people use to reach the web UI, nothing appended. The Admin sets it in Settings → Server (web and desktop) or with the `public_url` seed key. `oidc_external_url` is still read as an alias: its value plus the base path. Validation: `http` or `https`, no query or fragment, trailing slash trimmed; `http` is accepted with a warning ("Links over http can't be copied with one click on other machines"). Hint under the field: "Used in links you copy. Leave empty to use the address in your browser." When set it is used for the single sign-on callback (`oidc_redirect_url` still wins) and for sign-in links; clients read it from `GET /api/v1/version` as `public_url` (`null` when unset). Changing it emits `config_changed` `settings` once 04 is in. See spec, Public URL.

**Blocked by:** none

**Status:** done

- [x] Seed key, alias, and both set → `public_url` wins; the alias gets the base path appended
- [x] Validation errors and the http warning, localized (en, de)
- [x] The OIDC callback and sign-in links use it when set, the request's address when not
- [x] `GET /api/v1/version` returns it
- [x] Docs: README / config reference mention `public_url` and the alias

- 2026-12-10, orchestrator: built. Server: Public URL setting (seed `public_url` / `LOCATE64_PUBLIC_URL`, locked when seeded; `oidc_external_url` + base path is its alias, `public_url` wins); admin `GET/PUT /api/v1/admin/settings/public-url` (400 `invalid_public_url` with reason, 409 `locked`, audited `public_url.change`, `config_changed settings` to every client); `/api/v1/version` returns `public_url`; OIDC callback `redirect_url` > Public URL > request address, so OIDC starts with issuer + client id alone; sign-in links carry the full `url`. Core: `PublicUrlView`, `AdminPublicUrlRequested/Set`, `AdminOutcome::SignInLink { url }`. Web: `AdminPublicUrl.svelte` in Settings → Server. Desktop: Public URL line right under the Server line (Databases heading below it). Docs: deployment.md "Public URL". Browser and desktop hand checks still to do.

## Comments

- 2026-12-13, status check: every box is met in the code, tests and docs, so this is done. The field has not been looked at in a browser or the desktop window; no box asks for that.
