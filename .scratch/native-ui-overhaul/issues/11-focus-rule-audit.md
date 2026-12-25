# 11: No UI appears, disappears or moves because focus changed

**What to build:** Audit both UIs (every `.slint` window and every web component) for controls that appear, disappear, move or change because focus moved (`changed has-focus`, `on:blur`, `on:focus`, `focusout` handlers that change what is shown). Change each to happen on an explicit action or on a visibly awaited result. Add the rule to `docs/agents/implementation-workflow.md`'s review checklist (or the reviewer agent's checklist) so reviews check it. See spec, The focus rule.

**Blocked by:** 09

**Status:** done

- [x] The audit's list (location, what changed, the fix) under Comments
- [x] Reviewer checklist names the rule
- [x] Hand check of each fixed spot, both UIs

## Comments

- 2026-12-14, found in a hand check, for the list: in the web app the browser's own clear button of `input[type="search"]` (`QueryBar.svelte`) appears beside our "×" while the field has focus or the pointer is over it, and goes with it, so there are two. Hide `::-webkit-search-cancel-button`.

- 2026-12-14, orchestrator: The audit's list, reviewed independently (four rounds; the fourth by tests and on screen):

| Location | What changed on focus | Fix, or why kept |
|---|---|---|
| Web `QueryBar.svelte`, `input[type=search]` | The browser's clear button beside our "×" | Fixed: hidden in `app.css`; Edge's `::-ms-clear` / `::-ms-reveal` too (Edge itself not checked) |
| History limit (both UIs), network limit (desktop) | Leaving the field dropped an invalid text and its error line; the buttons below moved | Fixed: text and error stay; on closing a valid text is committed, the rest goes |
| Web Remap rules, error line | Came or went on leaving a box, above the import button | Fixed: its room is always kept |
| Web Public URL | Saved on leaving the field, answer lines came later | Fixed: "Set" or Return, "Saving…", room kept. Since settings-save/03 leaving the field commits again, without "Set": the status line keeps its room, so the commit and its answer move nothing |
| Desktop chip value editor | Cancelled on focus loss: chips moved, text lost | Fixed: ends with Return, Escape or a click on a chip; survives renders |
| Desktop Autocomplete list | Came back with the focus; Tab completed from it unseen | Fixed: dismissal held in the core until an edit or a caret the User moves |
| Desktop Transform note | Could wrap and move the rows below | Fixed: one line, elided, with tooltip |
| Slint's std `LineEdit` (Settings, wizard, dialogs) | "×" (password: eye) while focused and holding text | **Kept, the User decides:** no property for it in Slint 1.19; needs a text field of our own |
| Desktop History dropdown | Closes when the Query loses the focus | Kept: floats, moves nothing, does not come back (the web's does not close on blur) |
| Context menu, `search_window.rs` `FocusChanged` | Closes | Kept: a popup being dismissed |
| Desktop Database fields committing on blur | Value written; error rows have their room | Kept: "write when committed" |
| Desktop Action bar | Scrolls the button focused by Tab into view | Kept: needed for the keyboard; a click does not do it |
| Window focus: re-read of the Servers' Databases (both UIs) | Sources may change | Kept: asked for by the spec's "Live state" |
| `SignInLinkDialog.svelte` | Selects the URL | Kept: selection only |
| Focus rings, `KeyHolder`, `focused-line`, focus traps, `QueryBlurred` on a phone, `FocusChanged` senders | Ring, colour or bookkeeping | Kept: take no room |

Hand check passed: web: one "×"; "Clear History" reacts with an invalid limit above it; Public URL not saved on blur, refused text kept with its error, nothing below moves. Desktop: chip editor over Tab, window switch, a click on a Hit and typing in the Query; Autocomplete over a window switch, Shift+Tab, Left/Right and Tab; both limits. By tests only: Edge, the Transform note, "Keep mine" off for an invalid text, a limit committed on closing the window.
