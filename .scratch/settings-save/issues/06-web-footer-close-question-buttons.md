# 06: Web: the footer, Esc / × / backdrop, the close question, the marks and the button rule

**What to build:** In the web app (`web/src/components/Settings.svelte`, `WebLinks.svelte`, `admin/*.svelte`, `web/src/lib/settings-host.ts`), render what 01 to 04 give the model, the same as the desktop (05):

**Footer and closing**
- Add the footer with Close / Save.
- Esc, the × and a click on the backdrop send `CloseRequested`; a confirmation's own Esc still goes to that confirmation.
- Show the close question with Keep editing / Discard / Save.

**Removed buttons**
- Web links' Save, and the Set buttons (Public URL, limits, schedule where the web has it).

**Marks**
- "✓ Saved" and "Saving…".

**Button rule**
- One accent button per dialog or form, red destructive confirmations, red destructive menu items, neutral row Remove buttons and neutral Close.

See spec and ADR-0019.

**Blocked by:** 01, 02, 03, 04

**Status:** ready-for-agent

- [ ] Web tests (the existing Svelte/Vitest setup):
  - the footer label follows the view;
  - Esc, × and backdrop send `CloseRequested`;
  - a confirmation's Esc does not.
- [ ] wasm rebuilt; the web build passes
- [ ] Hand check in a browser: the prototype's six walkthroughs in light and dark, narrow and wide
- [ ] When both 05 and 06 draw "Saving…" from the marks: the core's `saving` fields of `PublicUrlView`, `ServerGlobalExclusionsView` and `WebLinkListView` are gone
- [ ] CHANGELOG entry (with 05 if done together)
