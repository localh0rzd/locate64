# 11: Appearance, language, History and thumbnail settings

**What to build:** Theme (follow OS / light / dark) and language (English, German; default from OS/browser) under `[appearance]`; History limit and Clear History under `[history]`; native thumbnail settings (slow-link toggle, per-mount size limit) using the content-access keys; Ctrl+, / Cmd+, opens Settings and every field is keyboard-reachable (stories 46–49, 64).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Changes write the expected keys and emit theme/language-changed events
- [ ] Clear History emits the clear command after confirmation
- [ ] Keyboard shortcut maps with Cmd on macOS
