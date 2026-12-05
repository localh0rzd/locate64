# 25: Alt+letter outside the search field is not typed into the Query

**What to build:**
- The search window model's key rule (`locate64-core` `search_window.rs`, `key_action`, the `Key::Char` arm) types a character into the Query when the key comes from outside the field. It does so when Ctrl is up or Alt is down: `(!modifiers.ctrl || modifiers.alt)`.
- The `|| modifiers.alt` part is for AltGr, which arrives as Ctrl+Alt on Windows and types characters such as `@` on many layouts.
- The rule also lets plain Alt+letter through. That letter is then typed into the Query and swallowed.
- In the GUI, Alt+letter is a menu mnemonic (Alt+V, View). On the web page (search-window/21 moved the key handling into the model), Alt+letter used to go to the browser. The old Svelte fallback excluded `altKey`.
- Change the rule so the model types a character only with neither Ctrl nor Alt, or with both (AltGr). Plain Alt+letter and plain Ctrl+letter are left to the host and the browser.
- Keep Meta excluded, as today.

**Blocked by:** none

**Status:** done

- [x] Plain Alt+letter outside the field is not claimed by the model. It is not typed, and on the web it is not `preventDefault`ed.
- [x] AltGr (Ctrl+Alt) characters outside the field are still typed into the Query
- [x] Core tests for both. The web key tests pass and the wasm package is rebuilt, if the web checks run in this environment. Otherwise say so on this ticket.

## Comments

- 2026-12-05, orchestrator: filed from the search-window/21 review, finding (c), left unfixed. The user asked for it to be fixed.
- 2026-12-05, orchestrator: done.
  - **Change:** the `Key::Char` arm of `key_action` now types a character only when `modifiers.ctrl == modifiers.alt`: neither key, or both (AltGr). Meta is still excluded.
  - **Tests:** `a_plain_alt_letter_outside_the_query_field_is_left_to_the_host` checks that plain Alt+V is not claimed, through `claims_key_outside_query_field` (the web/wasm path) and through `claims_key` with focus on the Results (the GUI path), and that it is not typed. AltGr was already covered by `an_altgr_character_outside_the_query_field_is_typed` and `altgr_characters_type_instead_of_triggering_shortcuts`.
  - **Web checks not run:** `node`, `npm` and `wasm-pack` are not installed in this environment, so the web key tests were not run and the wasm package was not rebuilt. The review read `web/src/lib/keys.ts`, `host.ts` and `web/tests/host.test.ts`. They only forward `altKey` and leave the decision to the model, so no web source change is expected. Rebuild the wasm package (`npm run wasm` in `web/`) and run `npm test` where Node is available.
  - **Outside this ticket:** in the GUI, plain Alt+letter is no longer typed, but the hand-built menu bar in `ui/main.slint` handles no Alt mnemonics either. So Alt+V now does nothing instead of opening View.
