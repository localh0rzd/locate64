# 16: Slint GUI renders the settings model

**What to build:** The Settings window in `locate64-gui` renders the model's view state and forwards input as events; the host executes its commands (config write, folder picker, keychain, `locate64 schedule`, Server calls, open in editor). No logic in the UI.

**Blocked by:** 01–11, 13–15 (can start on 01 and grow alongside)

**Status:** ready-for-agent

- [ ] Every native section is reachable and editable
- [ ] Manual checklist per OS: keychain storage, folder picker, schedule install, certificate confirmation
