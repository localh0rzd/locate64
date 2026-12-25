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

**Status:** done

- [x] Web tests (the existing Svelte/Vitest setup):
  - the footer label follows the view;
  - Esc, × and backdrop send `CloseRequested`;
  - a confirmation's Esc does not.
- [x] wasm rebuilt; the web build passes
- [x] Hand check in a browser: the prototype's six walkthroughs in light and dark, narrow and wide
- [x] When both 05 and 06 draw "Saving…" from the marks: the core's `saving` fields of `PublicUrlView`, `ServerGlobalExclusionsView` and `WebLinkListView` are gone
- [x] CHANGELOG entry (with 05 if done together)

## Comments

- 2026-12-25, orchestrator: landed after one review round.
  - While Esc opens the close question, the text field's own commit is held (`COMMITS` in `Settings.svelte`), so Discard can drop it. A new field that commits on `change` or `blur` has to be listed there.
  - The per-Root "add exclusion" text of the Database form is reported too. The suggested Remap rules editor is 10.
  - "Stop" (an Update), "Copy" and "Copy all" are accent buttons, not red: nothing is lost.
  - Hand check in Chromium with 92 screenshots: light and dark, 1200 and 375 px. Not checked: Safari, Firefox, a real phone, the German texts at 375 px on every page.
  - The web reads no `saving` field any more; the core drops them with 05.
  - Open questions about removals that do not ask, and about the browser's Back, are in 11.
