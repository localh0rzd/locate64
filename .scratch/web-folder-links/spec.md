# Spec: Web folder links

Status: ready-for-agent

Vocabulary follows CONTEXT.md (**Web link**, **Web folder link**, Published path, Hit). This builds on the finished Web links feature (`.scratch/web-links/spec.md`) and on ADR-0016, whose rule "the Server resolves, clients only render" holds here too. Settled in a grilling session on 2026-12-15.

## Problem Statement

A Hit with a Web link opens the file itself in a browser. Often I want the folder around it instead: to see the neighbouring files in copyparty, or to send someone the folder rather than one file. Today I have to copy the Web link and cut the file name off by hand. When the Hit sits exactly at a Web link's prefix, that hand edit even produces an address the rule doesn't cover.

## Solution

Every Hit the Server returns can also carry a **Web folder link**: the Web link of the folder that holds the Hit, or of the Hit itself when it is a folder. It always ends in `/`. The Server works it out with the same core function as the Web link, applied to the folder's Published path. The search-window model turns it into two actions: **Open web folder in browser** and **Copy web folder link**. They sit right after Open in browser and Copy web link in the row menu, the Action bar and the Preview, in the desktop GUI and the web app.

## User Stories

1. As a User, I want "Copy web folder link" on a Hit with a Web folder link, so that I can send someone the folder rather than the file.
2. As a User, I want "Open web folder in browser" on a Hit, so that I can see the file among its neighbours on the web file server.
3. As a User who selected a folder, I want the folder's own address, so that "web folder" always means the folder I'd browse into.
4. As a User who selected several files, I want one line per distinct folder, so that ten files in one folder don't copy ten identical lines.
5. As a User, I want Ctrl+Shift+O and Ctrl+Shift+K (Cmd on macOS) for the two actions, so that they mirror Ctrl+O and Ctrl+K.
6. As a User of the web app, I want the browser's own Ctrl+Shift+O / Ctrl+Shift+K whenever the actions don't apply, so that locate64 doesn't take them away for nothing.
7. As a User, I want a Hit sitting exactly at a Web link's prefix to get its folder's address only if some rule covers that folder, so that I never get an address outside what the Admin linked.
8. As a desktop user, I want the same two actions in the GUI, so that both apps behave alike.
9. As a client author, I want `web_folder_link` as an optional Hit field, so that old clients keep working.

## Implementation Decisions

- **Resolution (core).** `web_folder_link(published, kind, rules) -> Option<String>` in `locate64-core`'s `web_link.rs`. The folder is the Hit itself when `kind` is `Dir`, otherwise its parent Published path. A symlink counts as a file, even when it points to a folder. The folder is resolved with `web_link`, and a `/` is appended unless the result already ends in one. `None` when no rule covers the folder. The parent of a Windows-form path (`/C:/x`, `//host/share/x`) follows the same Published-path rules as everywhere else. No other code works out a Web folder link.
- **Hit field.** `Hit`, `HitJson` and `WireHit` gain an optional `web_folder_link`, which is left out when absent. The Server sets it next to `web_link` (`api.rs`, where it calls `web_link` per Hit) in search, paged search and Streaming mode. It does not depend on the viewer's Permission, like `web_link`.
- **Actions (search-window model).** Two new actions, placed right after `CopyWebLink`; they are absent, not disabled, when they don't apply:
  - `OpenWebFolderLink` appears when exactly one Hit is selected and it has a Web folder link. It emits `OpenUrl { url }`.
  - `CopyWebFolderLink` appears when every selected Hit has a Web folder link. It emits `CopyToClipboard { text }`: the distinct links in display order (as Copy web link), joined by newlines.
  - The row view gains `has_web_folder_link` for the Preview buttons.
- **Keys.** Ctrl/Cmd+Shift+O opens the web folder, and Ctrl/Cmd+Shift+K copies the Web folder link. Each is claimed only while its action is present, so the browser keeps the combination otherwise (Firefox's web console and bookmark library, Chrome's bookmark manager). Plain Ctrl+O and Ctrl+K now require Shift to be up, because today `key_action` ignores Shift and Ctrl+Shift+K already copies the Web link.
- **Labels.** English: "Open web folder in browser" and "Copy web folder link". German: "Web-Ordner im Browser öffnen" and "Web-Ordnerlink kopieren". Message ids `ui-OpenWebFolderLink` and `ui-CopyWebFolderLink`.
- **Hosts.** No new host commands: both hosts already execute `OpenUrl` and `CopyToClipboard`. The GUI and the web app render the two actions in the row menu, the Action bar and the Preview, after the existing two web-link buttons.

## Testing Decisions

- **Core:**
  - table tests for `web_folder_link`: a file gives its parent; a folder gives itself; a symlink gives its parent; a trailing `/` is always present and never doubled.
  - the prefix edge: a Hit at `/media` with only a `/media` rule has none; with rules for `/` and `/media` it gets the `/` rule's address.
  - a file directly in a prefix folder gives the rule's URL plus `/`; the encoding matches `web_link`'s.
  - `WireHit` without the field still deserializes.
- **Server**, in the API test style: a Hit has `web_folder_link` in search, paged search and Streaming mode; an own rule wins for the folder; a `metadata`-only Hit has it too.
- **Models:** event/command tests for:
  - when each action is present (one vs several Hits; one selected Hit without the field);
  - the copied text, with duplicates removed and display order kept;
  - Ctrl+Shift+O/K claimed only while the action is present;
  - Ctrl+O/K no longer reacting with Shift held.
- **Web:** jsdom tests that the Preview buttons send the two actions and are hidden without a link. **GUI:** the hand check list gains "open and copy a Web folder link".
- SSD-friendly builds (`scripts/cargo-dirs.sh`, one test binary per crate).

## Out of Scope

- Web folder links for local Hits (no Web links there, ADR-0016).
- Opening several folders at once.
- Settings for Web folder links: they follow the Web links rules, with nothing of their own to configure.
- Showing a separate marker on the row: the globe already says the Hit has Web links.
