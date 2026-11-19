# 06: Servers: add, password sign-in, keychain token, connection test, remove

**What to build:** Add a Server by URL; sign in with username and password, exchanging them for an API token stored via a keychain command (or a `0600` file in the config directory when no keychain, which Settings states); connection test showing reachability, version and User; sign out / remove revokes the token and offers to delete Synced indexes (stories 28–29, 31, 37–38). Host implements the keychain backends (Windows Credential Manager, macOS Keychain, Secret Service).

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/03` (tokens)

**Status:** ready-for-agent

- [ ] The password never appears in any command other than the sign-in call, nor in the written config
- [ ] Successful sign-in emits a store-secret command and writes the Server entry
- [ ] No-keychain input stores to the file and shows the note
- [ ] Remove emits revoke, delete-secret, and (after confirmation) delete-Synced-index commands
