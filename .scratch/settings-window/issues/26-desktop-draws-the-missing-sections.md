# 26: Desktop: draw the Settings sections that are still missing

**What to build:** The settings model has sections that `crates/locate64-gui` does not draw: Remap rules, the `locate64:` protocol registration, Guest access, API tokens and Saved searches. The Account page's own subtitle promises "API tokens and saved searches". Today they can only be changed in the config file or in the web app. Draw them, or decide which ones the desktop leaves out on purpose and change the texts.

**Blocked by:** none

**Status:** needs-triage

- [ ] Decide per section: draw it, or leave it out and say so in the spec
- [ ] The drawn ones follow native-ui-overhaul's layout rules and are checked by hand
- [ ] With them, the first box of settings-window/16 ("Every native section is reachable and editable") can be ticked

## Comments

- 2026-12-14: filed from a hand check. The gap has been noted under web-ui-redesign/09 and settings-window/16, but no ticket covered it.
- 2026-12-17: Remap rules moved to settings-window/27.
