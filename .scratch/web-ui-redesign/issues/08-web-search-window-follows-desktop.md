# 08: Web app: search window laid out like the desktop

**What to build:** The Svelte search window follows `crates/locate64-gui/ui/main.slint`: menu bar, toolbar (Query field with a clear × that keeps its slot, view-mode segments), chip row, Sources sidebar | results | Preview, status bar, each band at a fixed height. The × and Escape clear the Query (`QueryChanged("")`, and Escape through the keyboard model's `Cancel`). The Preview's actions are a column of equal-width, equal-height buttons with icons. A Guest sees "Sign in" in the menu bar and a note above the results. A Hit whose content isn't allowed shows a locked Preview with the model's reason and action (needs the `content_allowed` view field: add it to the search-window model here). Below 560px the segments are hidden (View menu keeps them); at or below 760px the sidebar and Preview start closed. Menus are clamped inside the window. See spec stories 5, 17–22.

**Blocked by:** 01, 05

**Status:** ready-for-agent

- [ ] jsdom: × and Escape clear the Query and keep focus in the field
- [ ] jsdom: band heights unchanged when a notice, a Query error or a long status appears
- [ ] Locked Preview for the Guest (Sign in) and a User (ask the Admin)
- [ ] Hand check at desktop and phone width against a running Server

## Comments

- 2026-12-09, from 07: the web host must render `view.folder_wizard`, execute `BrowseFolder{server,path}` (answer `FolderWizardBrowsed`), handle `OpenAddFolder{server}` by sending `FolderWizardOpened`, and add `AddFolder` to the menu and `types.ts`. Message ids are already in messages.ts.
