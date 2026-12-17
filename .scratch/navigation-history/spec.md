# Spec: Back and Forward through the Navigation history

Status: done

Vocabulary follows CONTEXT.md (**Navigation history**, **Window state**, Query, Source, Hit, Start panel, History, Viewer). Builds on `.scratch/window-state/` (done). The model-in-core rule of ADR-0001/0002 holds: the search-window model decides which change is a new entry and how an entry is restored; the web app only pushes, replaces and goes back. Settled in a grilling session on 2026-12-17.

## Problem Statement

The web UI now keeps the Window state in the address, but only with `replaceState`, so the browser's Back button ignores everything I do in the search window. On a phone, Back while a picture is open in the Viewer leaves the web UI altogether instead of closing the picture; Back after a search does not take me to the Start panel. Only the Settings dialog answers to Back today.

## Solution

The web UI adds an entry to the Navigation history for each change Back should undo, and updates the current entry for everything else. Back and Forward restore the window from the entry's Window state.

- **A new entry:** leaving the Start panel for a Query (typed, picked from the History or run from a Saved search); opening the Viewer; opening a phone sheet (Preview or Sources); opening the Settings dialog (as today).
- **The current entry is updated:** editing the Query, checking Sources, focusing another Hit (including the Viewer's previous/next and swipe), view settings (view mode, columns, sort, Preview pane, thumbnail size), the Settings category.
- **Closing goes back:** closing the Viewer, a sheet or the Settings dialog with its own controls (✕, Esc, a tap outside) goes back one entry, so Back afterwards never reopens it and Forward does. Clearing the Query back to the Start panel goes back too, when the entry below is the Start panel entry this window added; otherwise it only updates the current entry.
- **What Back restores:** the Query, the checked Sources, the focused Hit, the Viewer and the open sheet of the entry. The view settings stay as they are now: Back changes what I look at, not how it is laid out.

## User Stories

1. As a User on a phone looking at a picture in the Viewer, I want Back to close the Viewer on the same Hit, so that Back works like on every other phone app.
2. As a User with a phone sheet open, I want Back to close the sheet.
3. As a User who searched, I want Back to return to the Start panel, however many times I edited the Query, so that typing does not fill the Navigation history.
4. As a User back on the Start panel, I want Forward to bring back my last Query and the Hit I had focused.
5. As a User who closed the Viewer with ✕, I want Back to go to the Start panel, not to open the Viewer again.
6. As a User who cleared the Query, I want Back not to bring the cleared Query back as if I had never left.
7. As a User, I want Back and Forward not to add Queries to my History, so that the History stays what I typed.
8. As a User, I want Back not to change my view mode, sort or columns, so that the layout stays as I set it.
9. As a User going Back to an entry with the same Query, I want the Hits not to be searched again, so that closing the Viewer is instant and the list stays where it was.
10. As a User who reloaded the page, I want Back and Forward to keep working through the entries from before the reload.
11. As a User who signed out on a shared computer, I want Back to show nothing of my window, and the old address to be cleared as soon as it is reached, so that the next person sees neither my Query nor my Hit.
12. As a User whose first window came from a reload, a Hit link or a bookmark, I want Back from it to leave the web UI as a browser normally does.

## Implementation Decisions

- **The open phone sheet joins the Window state.** A new `sheet` key (`preview`, `sources`) in the fragment, so that Back can close a sheet and Forward reopen it. A reload brings it back too. The `window-state` spec and the Window state glossary entry are amended accordingly.
- **Navigation depth (search-window model).** The view gains `navigation_depth: u32`: 0 on the Start panel, +1 with a Query, +1 with the Viewer open, +1 with a sheet open. The web app compares it with the depth of the current entry: deeper pushes a new entry, shallower goes back one entry when the entry below has the new depth and this window added it (otherwise it updates the current entry), equal updates the current entry. The model alone decides what counts as a step; the web app never looks at the Window state's keys.
- **Navigating to an entry (search-window model).** A new event `WindowStateNavigated { state }`, sent on `popstate`. Unlike `WindowStateRestored` it is applied to a window that is already open:
  - the view settings in `state` are ignored;
  - when the Query and the checked Sources are those already shown, no search runs: only the focused Hit, the Viewer and the sheet change; otherwise the Sources are set and the Query runs as in `WindowStateRestored` (no History entry, the Hit is awaited and settled the same way);
  - the Viewer and sheet open or close to match the entry; an empty Query returns to the Start panel.
- **Settings dialog.** Its push on open and `history.back()` on close stay as today; the settings model is unchanged. A Back or Forward between two search-window entries while the dialog is closed goes to the search-window model only.
- **Web app (`App.svelte`, logic in `web/src/lib/`).**
  - Each entry's `history.state` records its navigation depth, whether this window added it, and its principal (the User's name or Guest). The hash writer's `replaceState` keeps that state.
  - A step is pushed or gone back on at once, not after the 300 ms quiet time: the pending hash write is flushed first, so the entry being left keeps the Window state at the moment of the step.
  - Going back because of a close or a cleared Query is the app's own `history.back()`; the `popstate` it causes must not undo the model's change (the entry it lands on already matches).
  - On `popstate` and on load, an entry whose recorded principal is not the signed-in one restores nothing and is replaced with the root path and no hash; it then takes the window shown now (its depth is recorded and the hash writer fills the address). While signed out the same goes, on `popstate`, for any entry with a hash; on a page load while signed out, for an entry that records a principal (a session that ends under an open window keeps its hash). An entry with no recorded principal (an OIDC sign-in return, a typed address) is restored as today.
  - Back from the window's first entry leaves the web UI; a new step after Back drops the Forward entries. Both are the browser's own behaviour.

## Testing Decisions

- **Core (`window_state`):** the `sheet` key round-trips and is left out when no sheet is open.
- **Search-window model**, event/command tests next to `tests/search_window_state.rs`:
  - `navigation_depth` for the Start panel, a Query, the Viewer, a sheet, and their combinations; editing the Query, focus, Sources and view settings leave it unchanged;
  - `WindowStateNavigated` with the same Query and Sources runs no search and keeps the list, closing or opening the Viewer and the sheet;
  - with another Query it runs it without a History entry and settles the Hit; with an empty Query it shows the Start panel;
  - it never changes the view settings and emits no `PersistViewSettings`;
  - `WindowStateRestored` with `sheet` opens the sheet on a phone (and is ignored otherwise).
- **wasm boundary:** the new event and view field pass through `locate64-wasm`.
- **Web**, jsdom tests with the real model (`tests/window-hash-app.test.ts` style) and a fake `history` for the step logic:
  - typing from the Start panel pushes one entry, further typing only replaces; Back returns to the Start panel;
  - opening the Viewer pushes; Back closes it on the same Hit with no new search; ✕ goes back, so a following Back reaches the Start panel;
  - clearing the Query goes back when this window added the Start panel entry, and replaces when the page loaded on a Query;
  - Forward after Back restores the Query, focused Hit and Viewer;
  - view settings are not changed by Back;
  - after Sign out, a Back to an entry of the signed-out principal restores nothing and clears the address; an entry with no recorded principal still restores after sign-in;
  - Settings opens and closes with Back as today, and a Back past it reaches the search-window entries.
- Hand check in the browser pane: phone size, Back closes the Viewer and then returns to the Start panel; desktop, Back and Forward through a search and the Viewer; Settings unchanged.
- SSD-friendly builds (`scripts/cargo-dirs.sh`, one test binary per crate); rebuild the wasm after the core changes.

## Out of Scope

- The desktop GUI (mouse side buttons, Alt+←); it can use `navigation_depth` later.
- An entry per Query edit, per focused Hit or per view settings change.
- Back restoring view settings.
- Menus, the History dropdown, selections of several Hits and notices: Back does not close a menu.
- Changing Hit links (`/open?…`) or the `/settings` route.
