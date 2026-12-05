# 25: Alt+letter outside the search field is not typed into the Query

**What to build:**
- The search window model's key rule (`locate64-core` `search_window.rs`, `key_action`, the `Key::Char` arm) types a character into the Query when the key comes from outside the field. It does so when Ctrl is up or Alt is down: `(!modifiers.ctrl || modifiers.alt)`.
- The `|| modifiers.alt` part is for AltGr, which arrives as Ctrl+Alt on Windows and types characters such as `@` on many layouts.
- The rule also lets plain Alt+letter through. That letter is then typed into the Query and swallowed.
- In the GUI, Alt+letter is a menu mnemonic (Alt+V, View). On the web page (search-window/21 moved the key handling into the model), Alt+letter used to go to the browser. The old Svelte fallback excluded `altKey`.
- Change the rule so the model types a character only with neither Ctrl nor Alt, or with both (AltGr). Plain Alt+letter and plain Ctrl+letter are left to the host and the browser.
- Keep Meta excluded, as today.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Plain Alt+letter outside the field is not claimed by the model. It is not typed, and on the web it is not `preventDefault`ed.
- [ ] AltGr (Ctrl+Alt) characters outside the field are still typed into the Query
- [ ] Core tests for both. The web key tests pass and the wasm package is rebuilt, if the web checks run in this environment. Otherwise say so on this ticket.

## Comments

- 2026-12-05, orchestrator: filed from the search-window/21 review, finding (c), left unfixed. The user asked for it to be fixed.
