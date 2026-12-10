# Spec: Native UI overhaul: standard widgets, consistent layout, live state, app icon

Status: ready-for-agent

Vocabulary follows CONTEXT.md (no new terms). Settled in a grilling session on 2026-12-10. Builds on web-ui-polish (see "Relation to web-ui-polish" below): read that spec first.

## Problem Statement

The desktop GUI (`locate64-gui`, Slint) does not behave or look like a native desktop app:

1. Menus do not behave like menus: with one menu open, hovering another menu title does not switch to it, and the menus are hand-built popups.
2. Windows (the Settings window above all) open too small and cut off content with no sign that anything is hidden.
3. Spacing, margins and text sizes are ad hoc (10.5/11/11.5/12/13 px text, spacing from 1 to 12 px chosen per spot); margins are too small.
4. Account management (Users, Tokens and sessions, the Servers list with its permanent "Add a Server" form) is ugly and wastes space: a row of buttons per item, inline forms and inline confirmations that push the page around.
5. "Continue as guest" appears only after the user clicks into the User name field. UI that appears because focus moved is confusing and must not exist anywhere.
6. After adding a Source, the app must be restarted to see it. Other state is loaded once the same way.
7. The app has no proper icon: windows show the generic one.

## Findings

- **Menus.** `ui/main.slint` builds its own `MenuTitle` / `MenuItem` / `MenuPanel`. Each title opens its own `PopupWindow` with `close-on-click-outside`, so an open menu cannot hand over to the next title on hover. The filter, column, Source row, save-target and Hit right-click menus are hand-built the same way. Slint 1.19 (our pinned version) has `MenuBar`, `Menu`, `MenuItem`, `MenuSeparator` and `ContextMenuArea`: native menus on Windows and macOS (via muda), Slint-rendered on Linux.
- **Custom components with a standard equivalent.** `PushButton` (→ `Button`), `IconButton` (→ `Button` with `icon`), `Check` (→ `CheckBox`), `Segments`/`Segment` (→ checkable `Button`s), the menu components. Customs without an equivalent: the Hit rows and their column `Header` (StandardTableView has no icons, match highlight or badges), the thumbnail grid, `Chip`, the Preview pane.
- **Sizes.** `SettingsWindow` has `preferred-width: 640px; preferred-height: 560px` with a 190 px category list, so rows with 3–4 buttons are clipped sideways. No window has a minimum size derived from its content; no window remembers its size.
- **Continue as guest.** The URL field asks the Server what it offers (`lookup-server`) only when it loses focus (`ui/settings.slint`, `changed has-focus`), so the guest offer appears when the user clicks the next field.
- **Settings saving is mixed.** The Databases page writes on Apply (core `SettingsWindowEvent::Apply`, `apply_enabled`); Servers, Users, sync options act at once; an outside config edit while dirty shows a Reload/Overwrite banner. The Settings model is shared core: the web UI renders the same model.
- **Stale state in the desktop GUI** (all loaded once at startup):
  - Sources: `LocalSearcher::open` (`host.rs`) and `ServerSearcher::discover` (`server.rs`) build fixed lists; `SearchWindow::new` takes `sources` once and no event changes them (`present.rs` assumes a window's Sources are fixed; `main.rs` comment "Servers added in Settings appear in the sidebar after a restart"). `searcher.reopen` only knows startup ids.
  - Per Server: update watchers and their targets (`main.rs`, `update_host.rs` OnceLock), sync services (`sync_host.rs` OnceLock, reads `synced` at startup), account Saved searches (`storage.rs` `startup_jobs`), TLS pins (`HttpTransport::for_config`, captured at startup). A Server unreachable at startup only ever shows its Synced Databases.
  - Language (`settings.rs` TODO, read once in `main.rs`), thumbnail settings (`main.rs`).
  - Remap rules: the desktop GUI never sends `SearchWindowEvent::RemapRulesChanged`, so the search window never applies them (a bug, not just staleness).
  - Already live: theme, history limit, clear history, columns and view settings.
  - Reusable: `ConfigPoller` (`config_watch.rs`), the `Environment` callbacks (`main.rs`, `settings_app.rs`).
- **Icon.** `packaging/linux/locate64.svg` exists (a plain magnifier on blue) but no Slint window sets `icon`, the Linux window has no app id matching `locate64-gui.desktop`, and the Windows `.exe` embeds no icon.

## Decisions

### Look and layout

- **One look on every platform**, Fluent-based (Slint's default style here). No per-platform styles.
- **Standard widgets first.** Wherever a Slint std-widget or built-in element does the job, use it; a custom component stays only where none can, with a one-line comment saying why. Kept customs: Hit rows and column header, thumbnail grid, filter Chips, Preview pane, and one new `SettingsRow` composed only of standard parts.
- **Design tokens** in `ui/pal.slint`, next to the colours:
  - Spacing on a 4 px base: `xs` 4, `s` 8 (inside a group), `m` 12 (label to control), `l` 24 (between sections; window and page margins).
  - Type ramp: Caption 12 px, Body 14 px, Body strong 14 px semibold (section headers), Subtitle 20 px (page titles). The Hit list stays at 13 px for density.
  - No raw px spacing, padding or font size elsewhere in `.slint`; review rejects them.
- **Window sizes.**
  1. Each window opens at a comfortable default (Settings 960×680), capped at 90% of the work area.
  2. A window cannot be resized below what its content needs (a minimum derived from the layout).
  3. Each window remembers its size; a stored size below the new minimum is ignored.
  4. Nothing is clipped sideways: a row that does not fit wraps its buttons to a second line.
  5. A page that overflows vertically shows a visible scrollbar.
  6. Dialogs size to their content, never to a fixed size.
- **Settings layout** (Windows 11 Settings / GNOME / macOS System Settings pattern): category list on the left; a page title; sections with Body-strong headers; each setting a `SettingsRow` (name plus muted description left, control right-aligned); lists of things (Servers, Databases, Users, tokens, sessions) as boxed lists, one compact row per item, secondary actions in a "⋯" menu.

### Menus and shortcuts

- The menu bar becomes Slint's `MenuBar`; every other menu (Hit right-click, filter, column, Source row, save target) becomes a `Menu` via `ContextMenuArea` or a button-opened menu. Popups that are forms, not menus (Save search), stay popups/dialogs.
- Shortcuts: Ctrl+, Settings; Ctrl+1 / Ctrl+2 / Ctrl+3 Details / List / Thumbnails; Ctrl+S Save search; Esc Cancel streaming; F10 (and Alt on Windows/Linux) opens the menu bar. Each is checked against the keys the search window already claims (`key-input`); a clash is reported, not silently resolved.
- Every shortcut is learnable: it shows next to its menu item, and toolbar buttons that have one name it in their tooltip ("Settings (Ctrl+,)").

### Dialogs and confirmations

- Nothing appears inline to ask a question. Every confirmation and every small form (Add User, Reset password, trust a certificate, stop an Update, remove a Server, delete a Database or User, revoke a token, end a session, delete a Synced index or an Index) is a modal dialog on Slint's `Dialog`, so buttons follow the platform's order. The destructive button names its action ("Delete User"), never "OK".

### Saving Settings

- Every change is saved at once: a checkbox or choice when changed, a text field when it loses focus or on Return. An invalid value shows its error under the field and is not saved. The Apply button and Discard go away.
- Anything that deletes or removes something (the list above) asks first, in a dialog.
- A config file changed outside the window is shown live, unless the user is in the middle of editing a field that the outside change also touched: then that field is marked and offers "Use the file's value" / "Keep mine".
- The model is shared core, so the web UI's Settings follows the same rules (its Apply button goes too).

### Signing in to a Server

- "Add Server…" opens a dialog in two steps: enter the URL and press **Connect** (Return does the same); the dialog then shows what that Server offers: the password form, "Sign in with SSO" and "Continue as guest", each only if offered, or why it cannot be reached. "Sign in" on a guest Server row opens the same dialog at step two.
- **The focus rule** (both UIs, all windows): controls never appear, disappear or move because focus changed. They change only after an explicit action, or after a result the UI visibly waits for (spinner or status text). Reviewers check it.

### Account management

- Users: a boxed list, one row per User with name, badges (Admin, Disabled) and last sign-in when the Server reports it; Reset password, Disable/Enable, Delete and "Sessions and tokens…" in a "⋯" menu. "Add User…" opens a dialog.
- Tokens and sessions are shown per User in a "Sessions and tokens" dialog, not as one long list for all Users.
- Servers (the user's own): a boxed list, one row per Server with its status; Test, Sign in / Sign out, Remove in a "⋯" menu; "Add Server…" button below the list.

### Live state

Every change reaches open windows without a restart:

- Made in this app: at once. Made by another local process (the CLI, a hand edit of the config file): within a second or two, via the config watcher. Made on a Server: via web-ui-polish/04's `config_changed`, on window focus, and at the latest within 60 s.
- When Sources change during a search: a new Source appears in the sidebar enabled, the current Query also runs against it and its Hits merge in without disturbing the sort or the selection; a removed Source (or one the viewer lost access to) takes its Hits with it, selected Hits from it are deselected, the Preview closes if it showed one, and the status bar says "Database '<name>' is no longer available". Sidebar state (collapsed, unchecked) is keyed by Source id, not position.
- Covered here (never involves the Server): local Databases added, removed or renamed in Settings or the config file; Databases newly marked synced; Servers signed in to or removed after startup with their update watchers, sync services, account Saved searches and TLS pins; a Server unreachable at startup coming back; language; thumbnail settings; Remap rules.

### App icon

- A new icon: a document with a magnifying glass over it, in the accent blue (`Pal.accent` light value), legible at 16 px. One SVG source; PNG sizes and a Windows `.ico` are generated from it.
- Set on every Slint window; the Linux window's app id / WM class matches `locate64-gui.desktop`; the `.exe` embeds the `.ico`; the web UI uses the same picture as its favicon.

### Verification

- Model changes: core tests, as now.
- Visual tickets: a hand check in a private headless gnome-shell (see the GUI hand-check memory/notes), with screenshots in light and dark, at each touched window's default size and at its minimum size. The ticket fails if anything is clipped or overlaps.
- Windows: one hand check by the user at the end (native menus via muda), ticket 16.

## Relation to web-ui-polish

- **web-ui-polish/04** (`config_changed` SSE event, refetch per part, in-place Sources update in the search window) is the Server side of live state and comes first. This spec adds no Server event of its own.
- **web-ui-polish/03** (searching indicator) is built for both UIs; only its desktop hand check is open, and it stays in that ticket.
- **web-ui-polish/08** (desktop Copy link) stays there.
- **web-ui-polish/09** (new): the web UI's Admin flag and account Saved searches follow changes live.
- None of web-ui-polish 01–08 overlaps the visual work here.

## Out of scope

- Per-platform styles (Cupertino, Qt/KDE native style).
- Restyling the web UI (web-ui-polish and web-ui-redesign own it), beyond what the shared Settings model forces (Apply goes away) and the focus rule.
- New Server APIs (last sign-in is shown only if the Server already reports it).
