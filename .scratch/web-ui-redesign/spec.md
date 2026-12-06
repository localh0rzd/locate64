# Spec: Web UI that follows the desktop app

Status: ready-for-agent

Vocabulary follows CONTEXT.md. The look was settled by a throwaway prototype (`web/src/prototype/`, run with `npm run prototype` from `web/`; captured on branch `prototype/web-ui-a`). Variant **A** won on 2026-12-05: a Settings window with categories and a four-step add-folder wizard. Its `NOTES.md` records the question, the three variants and the decisions. This spec turns it into real work over the existing models (search-window, settings-window, guest-access). "No behaviour is decided in Svelte" still holds: whatever the prototype did in Svelte goes into the core models here.

Web links (the copyparty feature from the same prototype) have their own spec, `.scratch/web-links/`.

## Problem Statement

The web app doesn't look or behave like the desktop app, so moving between them means relearning it. Settings are hard to find: they hide behind the User menu's "API tokens". Adding a folder to the Server means filling a form with Scan path, Published path and exclusions without knowing what they do or what will be indexed. And the search window is broken in ways that make it hard to use: typed characters come out in reverse order, the bands jump in height as results and notices come and go, and popovers and buttons overlap the results.

## Solution

The web search window takes the desktop's layout: a menu bar (File, Edit, View, Tools, Help), a toolbar with the Query field, a chip row, the Sources sidebar | results | Preview, and a status bar, each band at a fixed height. Settings open as a dialog over the search window from Tools ▸ Settings, the gear and Ctrl+,. The dialog lists **categories**, and which ones depend on who is viewing:

| Viewer | Categories |
| --- | --- |
| Admin | General · Indexed folders · Web links · Account · Server |
| User | General · What you can search · Web links · Account |
| Guest | Sign in · General · What guests see |

The categories live in the settings model, so the desktop Settings window gets the same ones (its native-only sections slot into them). Adding a folder is a wizard: **Folder** (browse the Server's folders) → **Where it shows** (Source and Published path, with an example Hit) → **What to skip** (presets and patterns, with a sample of what is skipped) → **Web link** (optional). Editing a folder reuses the wizard.

## User Stories

### Finding things

1. As a user, I want Settings under Tools, behind a gear and on Ctrl+, as on the desktop, so that I find them where I expect.
2. As a user, I want Settings to open over my search and close back to it, so that I don't lose the Hits I was looking at.
3. As a user, I want Settings split into a few categories with a one-line description each, everyday ones first and Server administration last, so that I find a setting without knowing the domain words.
4. As a User, I want a read-only "What you can search" that lists the folders I can search and whether I may open them or only see names, so that I know why something is missing.
5. As a Guest, I want "Sign in" in the menu bar, in a note above the results and first in Settings, so that I can get to my account.
6. As a Guest, I want my General settings and History kept in this browser, and told so, so that I'm not surprised they don't follow me.
7. As a Guest, I want "What guests see", so that I know what signing in would add.
8. As the Admin, I want Users, Access rules and Guests together under Server, so that everything about who sees what is in one place.

### Adding a folder

9. As the Admin, I want "Add a folder…" in Tools and in Indexed folders, so that I can start from either.
10. As the Admin, I want to browse the Server's folders (Up, breadcrumbs, typed path) instead of typing a Scan path blind, so that I pick a folder that exists.
11. As the Admin, I want the wizard to suggest a Source and a Published path, and show an example Hit as people will see it, so that I understand the Published path without reading about it.
12. As the Admin, I want common skip presets (`.git`, `node_modules`, caches, thumbnails) and my own patterns, with a sample of what will be skipped, so that I keep noise out.
13. As the Admin, I want to add a Web link as the last, optional step, so that the folder opens in a browser right away.
14. As the Admin, I want "Edit…" on a folder to open the same wizard on that folder, so that editing works the way adding did.
15. As the Admin with nothing indexed yet, I want Indexed folders to open the wizard, so that the first step is obvious.

### A search window that behaves

16. As a user, I want what I type to appear in the order I typed it, however fast I type, so that I can search at all.
17. As a user, I want an × at the end of the Query field, and Escape, to clear it, so that starting over is one action.
18. As a user, I want the toolbar, chip row and status bar to keep their height whatever happens, so that nothing jumps under my pointer.
19. As a user, I want menus and popovers kept inside the window and never on top of the column headers or the row I'm pointing at, so that I can read and click everything.
20. As a user, I want the Preview's actions as a column of equal buttons, so that they are easy to hit.
21. As a user, I want a Hit I may only see by name to show a locked Preview with a hint to sign in (Guest) or ask the Admin (User), so that I know why there is nothing to see; its Web link, if it has one, stays available.
22. As a phone user, I want the Query field to stay usable, with the panes closed at first, so that the results are visible.

### Desktop

23. As a desktop user, I want the Settings window to use the same categories, so that both apps match.

## Implementation Decisions

- **Settings categories in the model.** `SettingsCategory { General, IndexedFolders, WebLinks, Account, Server, WhatYouCanSearch, SignIn }` groups the existing `SettingsSection`s; `SettingsView.categories` is the ordered list for this viewer and platform, each with a label id and a note id. `CategoryChosen(c)` / `SettingsOpened { category: Option<_> }` select one; a request for a category the viewer doesn't have falls back to the first. Mapping:
  - General: Appearance, History, Thumbnails (native, or the Admin on the web), Protocol, Search locally (web, when on).
  - Indexed folders: native local Databases and Schedule; for the Admin of a Server, its Databases and Global exclusions.
  - Web links: the web-links spec's category, plus Remap rules ("Paths on this computer") where the platform has them.
  - Account: sign-in state, change password, API tokens, the Saved searches link (web); Servers (native).
  - Server (Admin): Users, Access rules, Guest access and the Guest's rules, Update history.
  - What you can search / What guests see: read-only list from the viewer's effective Rule set.
  - Sign in (Guest, first).
- **Where Settings opens.** The search-window model gets `MenuAction::Settings` (Tools menu, gear, Ctrl+,) emitting `OpenSettings { category }`. The User menu's "API tokens" item becomes "Account…", opening the Account category. The web host renders Settings as a modal dialog over the search window (focus trapped, Escape closes, the `settings` route opens it); the desktop host keeps its separate window.
- **Self effective rules.** `GET /api/v1/user/effective-rules` answers any viewer (User or Guest) with their own effective Rule set, the same shape as the Admin's per-User endpoint. Needed for "What you can search".
- **Folder browsing.** `GET /api/v1/admin/browse?path=` (Admin only) lists a Server folder's subfolders: `{ path, parent, entries: [{ name, is_dir, symlink }] }`, sorted, hidden entries included and marked, capped at 2000 with `truncated: true`. Errors: `not_found`, `not_a_directory`, `permission_denied`. It lists the Server's filesystem (Scan paths), not the Index, because the folder may not be indexed yet. Audit-logged.
- **Add-folder wizard in the model.** A settings sub-model with steps `Folder → WhereItShows → WhatToSkip → WebLink`, Back/Next/Finish, per-step validation, `BrowseFolder(path)` commands, the suggested Source (existing Database or a new one named after the folder) and Published path (the Scan path unless a known container prefix), an example Hit line, skip presets, and a sample of skipped entries from the browsed listing. Finish emits the existing Admin calls (create Database / add or replace Root) and, if a link was given, the web-links store call. Edit opens it on an existing Root.
- **Search window bands.** The web host gives the menu bar, toolbar, chip row and status bar fixed heights; notices that come and go are overlaid, not inserted; popovers are positioned inside the window and above the header. The model already decides the phone layout (`ViewState.phone`); the host hides the view-mode segments below 560px and starts the sidebar and Preview closed at or below 760px.
- **Query field.** The host keeps the caret with each edit (`QueryChanged` then `CursorMoved`, counting characters, not UTF-16 units). The clear × is a host button sending `QueryChanged("")`; Escape in the Query field maps to the keyboard model's existing `Cancel`, which clears a non-empty Query.
- **Locked Preview.** The search-window model marks a Hit `content_allowed: false` when the Server refused its content (403) or the viewer is the Guest on a `metadata` path; the Preview view then says why and which action helps (Sign in, or "ask the Admin").

## Testing Decisions

- **Core:** event/command tests for the categories per viewer and platform and the fallback; `OpenSettings` from the three entry points; the wizard's steps, validation, suggestions and the calls it emits on Finish and on Edit; the locked Preview reason per viewer.
- **Server:** API tests for `/user/effective-rules` (User, Guest) and `/admin/browse` (Admin only; the three errors; truncation; symlinks marked, not followed).
- **Web:** jsdom tests for the dialog (opens from menu, gear and shortcut; Escape closes; categories rendered from the view), the Query field order (`web/tests/query-bar.test.ts`), the clear ×, and a layout check that band heights don't change when a notice appears. A hand check in a real browser, desktop and phone width, against a running Server.
- **GUI:** the Settings window lists the categories; hand check.
- SSD-friendly builds (`scripts/cargo-dirs.sh`, one test binary per crate).

## Out of Scope

- Variants B (one settings page) and C (everything in the window).
- A file manager: the folder browser lists folders to pick one, nothing else.
- Moving or renaming Databases from the wizard.
- New themes or visual identity beyond following the desktop layout.

## Further Notes

- The prototype is throwaway; do not copy its Svelte. Its fixture store (`store.svelte.ts`) shows the intended behaviour, which belongs in the models.
- Ticket 01 is already implemented in the working tree (uncommitted `QueryBar.svelte`, `Results.svelte`, `app.css`, `web/tests/query-bar.test.ts`); it needs a review and a commit.
