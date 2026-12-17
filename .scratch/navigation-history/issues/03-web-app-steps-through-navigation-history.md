# 03: Web app steps through the Navigation history

**What to build:** In `web/src/App.svelte`, with the step logic in a testable `web/src/lib/` helper (next to `window-hash.ts`):
- **Steps.** After each view, compare the search-window model's `navigation_depth` with the current entry's (kept in `history.state`):
  - deeper: flush the pending hash write, then `pushState` a new entry (depth, added-by-this-window, principal) with the new hash;
  - shallower: when the entry below has the new depth and this window added it, `history.back()`; otherwise update the current entry;
  - equal: the hash writer's `replaceState` as today, keeping `history.state`.
- **popstate.** On the root route, send `WindowStateNavigated { state: <hash> }` to the search-window model. The `popstate` caused by the app's own `history.back()` must not undo the model's change. Settings' push and back, and the `popped` handler for `/settings`, keep working.
- **Principal.** An entry whose recorded principal is not the signed-in one (on `popstate` or on load) restores nothing and is replaced with the root path and no hash; while signed out, so is any entry with a hash. An entry without a recorded principal restores as today (OIDC return, typed address). Reuse `lib/principal.ts`.
- **CHANGELOG.** An entry under Unreleased: Back and Forward in the web UI close the Viewer and phone sheets and return from a search to the Start panel.

No `style=` markup (CSP).

See spec stories 1–12 and "Web app".

**Blocked by:** 02

**Status:** done

- [x] Unit: the step helper pushes, goes back or replaces for each depth change, with a fake `history`
- [x] jsdom with the real model: typing from the Start panel pushes once; Back returns to the Start panel; Forward restores the Query and focused Hit
- [x] jsdom: Viewer opens with a push; Back closes it with no new search; ✕ goes back, so the next Back reaches the Start panel
- [x] jsdom: clearing the Query goes back when this window added the Start panel entry, replaces after a load on a Query
- [x] jsdom: Back keeps the current view settings
- [x] jsdom: after Sign out, Back to the old principal's entry restores nothing and clears the address; an entry without a principal restores after sign-in
- [x] jsdom: Settings open/close and Back past it still work
- [x] Hand check in the browser pane at phone and desktop size

## Comments

The "added by this window" flag became `below` in each entry's `history.state` (`{depth, principal, below}`): the recorded depth of the entry this window pushed from, `null` when the entry was not pushed by this window (a load, a reload with no record). Back on a shallower step is taken only when `below` equals the new depth.
