# 06: Servers: add, password sign-in, keychain token, connection test, remove

**What to build:** Add a Server by URL; sign in with username and password, exchanging them for an API token stored via a keychain command (or a `0600` file in the config directory when no keychain, which Settings states); connection test showing reachability, version and User; sign out / remove revokes the token and offers to delete Synced indexes (stories 28–29, 31, 37–38). Host implements the keychain backends (Windows Credential Manager, macOS Keychain, Secret Service).

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/03` (tokens)

**Status:** done

- [x] The password never appears in any command other than the sign-in call, nor in the written config
- [x] Successful sign-in emits a store-secret command and writes the Server entry
- [x] No-keychain input stores to the file and shows the note
- [x] Remove emits revoke, delete-secret, and (after confirmation) delete-Synced-index commands

## Comments

- Done at model level (`settings_window.rs`; `[servers]` schema in core `Config`, `Config::parse_servers`). One Server operation (sign-in, sign-out, remove) runs at a time; revokes are answered with `TokenRevoked { url, token_id }` before secrets are deleted. Server gained public `GET /api/v1/version`. Host side (keychain backends, HTTP calls, `0600` token file) is NOT wired into `locate64-gui`; that moves to settings-window/16.
