# 13: Admin: Users and passwords

**What to build:** Admin-only section (absent for non-Admins): list/create/disable/delete Users and reset a password, using existing Admin endpoints (stories 52, 53 (password reset)). Generating a one-time sign-in link and listing/revoking any User's API tokens and sessions (stories 53 (link), 54) moved to settings-window/18, which waits for server/17.

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/03`

**Status:** done

- [x] Non-Admin input never shows the section
- [x] Each action emits the right Server call and renders scripted responses and errors

## Comments

- Model in `crates/locate64-core/src/settings_window/admin.rs`, tests in `crates/locate64-core/tests/settings_window_admin.rs`; the host half is `SettingsHost::admin` in `crates/locate64-gui/src/settings.rs` (tests in `crates/locate64-gui/tests/settings.rs`).
- The spec's premise (spec.md, "Server administration uses only the Admin endpoints the Server spec already defines") was wrong for two items: no Admin route lists or revokes another User's API tokens or sessions, and none generates a one-time sign-in link. Users, password reset (`PATCH /api/v1/users/{name}` with `password`), disable and delete exist. The missing part is split into server/17 and settings-window/18.
- Decided: whether the section shows is learned from the Server, not fixed by the host. `ConnectionInfo.is_admin` (`GET /api/v1/user`) adds the Server to the section, or drops it when false or when the token is rejected (`Unauthorized`; an unreachable Server changes nothing); a `NotSignedIn` answer to an Admin call, sign-out and removal drop it too. The model emits a `TestConnection` after each sign-in (after `StoreSecret` and `WriteConfig`) and, on the `Opened` event the host sends once, for each signed-in native Server without a changed certificate; neither changes the connection line. The GUI runs `TestConnection` on its own thread. `Platform.admin_servers` is only for the web, where the page's own Server is known.
- Decided: a User action is one command `AdminRequest { action }` and one answer `AdminResponded { call, result }`; `call` is the action without its password. After a successful change the model lists the Users again.
- Decided: the Admin cannot be disabled or deleted from the window (the Server refuses too: `admin_protected`), but enabling is allowed. Name and password are checked for emptiness locally; anything else the Server decides.
- Failures: 401 or no stored token is `NotSignedIn`, 403 `NotAllowed`, 409 `user_exists` / `admin_protected` by code (any other 409 is `ServerError`), 404 `NotFound` (on listing: `ServerError`), 400 `Invalid`.
- Deferred: the host does not use the Server's pin yet (plain HTTP only, as for sign-in); web host; English text for the new `settings-admin-*` ids in `format.rs`; rendering (settings-window/16).
- Tests were written alongside the model rather than strictly red-first.
