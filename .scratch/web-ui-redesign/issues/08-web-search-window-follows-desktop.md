# 08: Web app: search window laid out like the desktop

**What to build:** The Svelte search window follows `crates/locate64-gui/ui/main.slint`: menu bar, toolbar (Query field with a clear × that keeps its slot, view-mode segments), chip row, Sources sidebar | results | Preview, status bar, each band at a fixed height. The × and Escape clear the Query (`QueryChanged("")`, and Escape through the keyboard model's `Cancel`). The Preview's actions are a column of equal-width, equal-height buttons with icons. A Guest sees "Sign in" in the menu bar and a note above the results. A Hit whose content isn't allowed shows a locked Preview with the model's reason and action (needs the `content_allowed` view field: add it to the search-window model here). Below 560px the segments are hidden (View menu keeps them); at or below 760px the sidebar and Preview start closed. Menus are clamped inside the window. See spec stories 5, 17–22.

**Blocked by:** 01, 05

**Status:** done

- [x] jsdom: × and Escape clear the Query and keep focus in the field
- [x] jsdom: band heights unchanged when a notice, a Query error or a long status appears
- [x] Locked Preview for the Guest (Sign in) and a User (ask the Admin)
- [x] Hand check at desktop and phone width against a running Server

## Comments

- 2026-12-09, from 07: the web host must render `view.folder_wizard`, execute `BrowseFolder{server,path}` (answer `FolderWizardBrowsed`), handle `OpenAddFolder{server}` by sending `FolderWizardOpened`, and add `AddFolder` to the menu and `types.ts`. Message ids are already in messages.ts.
- 2026-12-09 (orchestrator): Implemented and reviewed twice; the hand check is left.
  - Escape in the Query field now clears a non-empty Query through the shared `Cancel`, so the desktop app behaves the same way (the spec asks for this).
  - A Hit's content is locked when the viewer has no `content` Permission on any Database, or after the Server answers 403 for it (`ContentRefused`, cleared on each new generation). A Guest on a `metadata` path is therefore locked after one request, not before: the search model has no per-path rules.
  - Narrow start uses `PanesStartClosed`, which does not persist.
  - The folder wizard from 07, Tools ▸ Add a folder… and "Edit…" per Root are in.
  - **For a human:** hand check at desktop and phone width against a running Server. Check that popups flip near the bottom edge, that the chip row and its editor work in a narrow desktop window and on a phone, that the notice floats above the status bar, and how the wizard looks.

- 2026-12-14, orchestrator: hand check by an agent in a Chromium browser pane against a running Server (2026-12-14) at 1200, 600 and 375 px: bands, menus, locked Preview with "Sign in", the row menu flips at the bottom edge, filter popups and the wizard fit the phone, the notice floats. Found: the browser's own clear button doubles the × while the field has focus (goes to native-ui-overhaul/11); uneven "Search … locally" rows in the sidebar and the notice over the Action bar's buttons in a narrow window (web-ui-polish/11). Not checked on a real phone. Done.
