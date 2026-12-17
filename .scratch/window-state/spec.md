# Spec: Window state in the web address

Status: done

Vocabulary follows CONTEXT.md (**Window state**, Query, Source, Hit, Hit link, Saved search, view settings). The model-in-core rule of ADR-0001/0002 holds: the search-window and settings models decide what the Window state is and how it is restored; the web app only writes and reads `location.hash`. Settled in a grilling session on 2026-12-17.

## Problem Statement

When I reload the web UI (F5, a crashed tab, a phone browser that drops the page in the background), I lose the window: the Query is gone, my Source choice is back to the default, the Hit I was looking at is no longer selected, the Viewer is closed and the Settings dialog is back on its first category. Only the per-Database view settings in `localStorage` survive, and with two tabs open even those come back as whatever the other tab wrote last.

## Solution

The web UI keeps the **Window state** in the address's hash, updated in place as the window changes, and restores it when the page loads. The address is for reloading the same tab, not for passing on: there is no format version, and nothing promises that an address works elsewhere or after an upgrade (a part that cannot be read is ignored).

The Window state is: the Query, the checked Sources, the focused Hit, the view settings (view mode, optional columns, sort, Preview open and width, thumbnail size), the Viewer open on the focused Hit, the open phone sheet (`sheet`: Preview or Sources) and the Settings dialog's category. The scroll position comes back by showing the focused Hit again, not as a pixel offset. Selections of several Hits, the sidebar, menus, the History dropdown and notices are not part of it.

## User Stories

1. As a User, I want a reload to bring back my Query, so that I don't retype it.
2. As a User, I want a reload to keep the Sources I checked, so that the search covers the same Databases.
3. As a User, I want a reload to select and scroll to the Hit I had focused, and preview it if the Preview was open, so that I continue where I was, even if the Index has a new Index version by then.
4. As a User with two tabs on the same Database, I want each tab to keep its own view mode, sort and columns over a reload, so that one tab's change doesn't show up in the other.
5. As a User looking at a picture in the Viewer, I want a reload to show the same picture in the Viewer, so that browsing a folder of photos survives the phone dropping the tab.
6. As an Admin in Settings, I want a reload to stay on the category I was on, so that I don't hunt for it again.
7. As a User, I want a reload not to add the Query to my History, so that the History stays what I typed.
8. As a User, I want restoring a window not to change my stored view settings, so that a reload never changes my defaults.
9. As a User whose Database was removed or whose Hit is gone, I want the rest of the window back without an error, so that a reload is never worse than a fresh start.
10. As a User signed in through OIDC whose session ended, I want to land on the same window after signing in again, so that a sign-in doesn't cost me my place.
11. As a User, I want Back and Forward to behave as today, so that typing does not fill the browser history.
12. As a User who signs out, I want the address to forget my window, so that whoever signs in next in this tab doesn't see my Query.

## Implementation Decisions

- **Format (core).** A new `window_state` module in `locate64-core` with a `WindowState` value and lenient `to_fragment` / `from_fragment`. The fragment is readable `key=value` pairs joined by `&`, each value percent-encoded; a value equal to the default is left out, so a fresh window has an empty hash. Keys:
  - `q` the Query;
  - `src` the checked Sources' Database names, comma-separated (left out when the default Sources are checked);
  - `hit` the focused Hit as `<database>:<published path>`, each part percent-encoded;
  - `view` (`details`, `list`, `thumbs`), `cols` (optional columns in order), `sort` (`ranked` or `<key>-<asc|desc>`), `preview` (`0`/`1`), `pw` (Preview width), `ts` (thumbnail size);
  - `viewer=1` the Viewer is open on the focused Hit;
  - `cat` the Settings category.
  
  Unknown keys, and a value that does not parse, are ignored one by one; the rest still applies. No version key.
- **Two models, one fragment.** The search-window model's view gains `window_state: string` (every key but `cat`); the settings model's view gains `window_state: string` (`cat` only, empty when the dialog is closed). Both parse with the same core module. The web app joins the two non-empty parts with `&`, and on load hands the whole fragment to both models; each reads its own keys.
- **The Viewer moves into the model.** Today it is a flag in `Search.svelte`. The search-window model gains `ViewerOpened` / `ViewerClosed` events and a `viewer_open` view field, with the rules the web app now applies itself: it opens only on a focused Hit the Viewer can show, and closes when the focus leaves Results or there is no focused Hit.
- **Restoring (search-window model).** A `WindowStateRestored { state }` event, sent after `Opened` instead of the Query `start` passes today:
  - Sources named in `src` that the viewer can see are checked, all others unchecked. If none of them is visible, the default Sources stay checked and the existing `source_gone` notice says so. Missing Sources are otherwise dropped quietly.
  - The Query is set and run without `EnterPressed`: it does not go into the History (as a followed Hit link).
  - The restored view settings win over the `ViewSettingsLoaded` answer to the `LoadViewSettings` the Source toggles cause, and are not persisted (no `PersistViewSettings` for them, as for any restored settings). A later change by the User persists as today.
  - The focused Hit is settled as a followed Hit link's is: once it shows, it is focused, selected and scrolled into view (and previewed if the restored Preview state is open: the restore does not open the Preview; the phone's sheet opens only when `sheet` names it); once the search settles without it, nothing is focused and nothing is said (no `hit_link_gone`). `viewer=1` opens the Viewer once the Hit is focused, if the Viewer can show it.
- **Restoring (settings model).** `SettingsOpened`'s category comes from `cat` when the page loads on `/settings`. A category the viewer does not have (a Guest, a non-Admin) falls back to the first, as an unknown one does today.
- **Web app.**
  - After each view, the app compares the joined fragment with `location.hash` and, once the window has been quiet for about 300 ms, writes it with `history.replaceState` (same pathname and search, no new history entry). A reload in the middle of typing may lose the last characters; that is accepted.
  - On load, a non-empty hash on the root or `/settings` route is handed to the models. A followed Hit link (`/open?…`) wins: it is followed as today and the address then becomes the root path, with the hash written from then on. A `resync`'s `resume` still applies when there is no hash to restore (other routes, an empty window); otherwise a resync restores the window from the flushed hash like a reload, and the hash wins over `resume`.
  - Opening Settings pushes `/settings` with the current hash; closing it goes back as today, and the hash is rewritten from the model afterwards if it differs.
  - Sign-out clears the hash (`replaceState` to the root path, no hash). Sign-in redirects already carry the hash (`returnPath` in `oidc-sign-in.ts`); nothing changes there.
  - `Search.svelte` renders the Viewer from `view.viewer_open` and sends the two events instead of keeping its own flag.

## Testing Decisions

- **Core (`window_state`):**
  - round trips of every key, including a Query and Published paths with `&`, `=`, `#`, `:`, `,`, `%`, spaces and non-ASCII characters;
  - defaults are left out, and an all-default state gives an empty fragment;
  - unknown keys and unparseable values are ignored while the rest applies.
- **Search-window model**, as event/command tests (with the existing Hit link tests as the pattern):
  - `window_state` follows the Query, Source toggles, focus, view settings and the Viewer;
  - restoring checks the named Sources, runs the Query, and adds no History entry;
  - restored view settings win over a `ViewSettingsLoaded` that answers afterwards, and emit no `PersistViewSettings`;
  - the focused Hit is selected and previewed once it arrives; a Hit that never arrives leaves no focus and no notice;
  - an unknown Source is dropped; no visible Source leaves the defaults plus `source_gone`;
  - the Viewer's open and close rules, including `viewer=1` with a Hit the Viewer cannot show.
- **Settings model:** `window_state` follows the open category; restoring an unavailable category opens the first.
- **wasm boundary:** the new events and view fields pass through `locate64-wasm`.
- **Web**, as jsdom tests with the real model (`web/tests/app.test.ts` style):
  - the hash is written after a quiet moment and not on every keystroke, and never with `pushState`;
  - a load with a hash restores the Query, Sources, focused Hit, Viewer and Settings category;
  - a Hit link wins over a hash;
  - sign-out clears the hash;
  - opening and closing Settings keeps the hash.
- SSD-friendly builds (`scripts/cargo-dirs.sh`, one test binary per crate); rebuild the wasm after the core changes.

## Out of Scope

- Sharing: no promise that a Window state address works for another person, in another browser or after an upgrade; no version key; no "copy window link".
- Back/Forward through earlier Window states.
- The desktop GUI.
- Scroll offsets, selections of several Hits, the sidebar, menus and notices.
- Changing Hit links (`/open?…`) or the `/settings` route.
