# 11: No UI appears, disappears or moves because focus changed

**What to build:** Audit both UIs (every `.slint` window and every web component) for controls that appear, disappear, move or change because focus moved (`changed has-focus`, `on:blur`, `on:focus`, `focusout` handlers that change what is shown). Change each to happen on an explicit action or on a visibly awaited result. Add the rule to `docs/agents/implementation-workflow.md`'s review checklist (or the reviewer agent's checklist) so reviews check it. See spec, The focus rule.

**Blocked by:** 09

**Status:** ready-for-agent

- [ ] The audit's list (location, what changed, the fix) under Comments
- [ ] Reviewer checklist names the rule
- [ ] Hand check of each fixed spot, both UIs

## Comments

- 2026-12-14, found in a hand check, for the list: in the web app the browser's own clear button of `input[type="search"]` (`QueryBar.svelte`) appears beside our "×" while the field has focus or the pointer is over it, and goes with it, so there are two. Hide `::-webkit-search-cancel-button`.
