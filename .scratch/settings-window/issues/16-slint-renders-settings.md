# 16: Slint GUI renders the settings model

**What to build:** The Settings window in `locate64-gui` renders the model's view state and forwards input as events; the host executes its commands (config write, folder picker, keychain, `locate64 schedule`, Server calls, open in editor). No logic in the UI.

**Blocked by:** 01–11, 13–15 (can start on 01 and grow alongside)

**Status:** ready-for-agent

- [ ] Every native section is reachable and editable
- [ ] Manual checklist per OS: keychain storage, folder picker, schedule install, certificate confirmation

## Comments

- From settings-window/06: the host must execute the Servers commands: `SignIn` (POST /api/v1/session, POST /api/v1/tokens with `X-Locate64-Csrf`, DELETE /api/v1/session), `TestConnection` (/healthz, /api/v1/version, /api/v1/user), `RevokeToken` (always answer `TokenRevoked`; 404 counts as Ok), `StoreSecret`/`DeleteSecret` via Windows Credential Manager, macOS Keychain, Secret Service, or a `0600` file in the config dir when `Platform.keychain` is false, and `DeleteSyncedIndexes`.
