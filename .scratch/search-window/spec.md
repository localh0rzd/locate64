# Spec: Search window

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §4 and §6 ("Search window", agreed 2026-11-19), and ADR-0001, ADR-0002, ADR-0005, ADR-0006, ADR-0010. Folder size surfaces are specified separately in `.scratch/folder-size/` (issue 12 there depends on this spec).

## Problem Statement

locate64 has a query language, Sources, Synced indexes, Remap rules and Streaming mode, but no window to use them in. I want to type a few letters and see matching files right away, narrow them with filters I don't have to memorise, and act on a Hit: open it, open its folder, copy its path. That should work whether the Hits come from my own disk, a Server or a Synced index of a Server that is currently offline. It should feel the same in the native GUI and in the browser, and phones should be supported too. When a Server search is slow, the list should not jump around while I'm reading it. When something is wrong (a Server is unreachable, there are too many Hits, a remote file can't be reached from this machine), the window should say so rather than fail silently.

## Solution

One search window, laid out the same in the Slint GUI and the Svelte web app, with native-only and web-only parts marked. All of its behaviour lives in a new UI-agnostic **search-window model** in `locate64-core` (exposed to the browser through `locate64-wasm`). The model takes events and produces a view state. Slint and Svelte only render that state and forward input to it.

The window consists of:

- **Query field.** Searches as you type for local Databases and Synced indexes. Server search runs on a typing pause or Enter. It has modifier autocomplete, a History dropdown and ☆ to save the search.
- **Filter chips** (Type, Size, Modified, Ext, plus "+ filter" for Created, Path, Regex, Case, Fold), kept in two-way sync with the Query.
- **View switcher:** Details | List | Thumbnails, with a size slider in Thumbnails view.
- **Collapsible sidebar** with the Sources tree (checkbox, health, last synced, Update progress, ⋯ menu per row) and Saved searches below it.
- **Results** in Ranked order by default, or sorted by a column. Matches are highlighted, and a ≈ marker shows Folded-name matches. In Streaming mode the row in view stays anchored and a "↑ N new above" pill appears.
- **Start panel** while there is no Query.
- **Action bar** while Hits are selected. File actions are greyed out when no Remap rule reaches a local path.
- **Preview pane,** toggled with Space.
- **Status bar** with the Hit count (or "1M+ — refine your Query"), time taken, selection count and total, Streaming progress with Cancel, and Source-health warnings.
- **Full keyboard model.**
- **Web-only parts:** a header, a per-Database "search locally" toggle and a mobile layout.

## User Stories

### Query field

1. As a user, I want the Query field focused when the window opens, so that I can start typing immediately.
2. As a user, I want typing anywhere in the window to go to the Query field, so that I never have to click into it first.
3. As a user searching local Databases or Synced indexes, I want results to update as I type (about 150 ms after my last keystroke), so that I see Hits without pressing Enter.
4. As a user searching a Server, I want Server search to run when I pause typing or press Enter, so that I don't flood the Server with a request per keystroke.
5. As a user with both local and Server Sources active, I want local Hits to appear as I type and Server Hits to join them after the pause, so that fast Sources aren't held back by slow ones.
6. As a user, I want a superseded search to be cancelled when I keep typing, so that stale Hits never overwrite newer ones.
7. As a user, I want autocomplete for modifiers (`size:`, `modified:`, `ext:`, `type:`…), so that I can learn the syntax while typing.
8. As a user, I want ↓ or Ctrl+H in an empty field to open my recent History, so that I can rerun a recent Query.
9. As a user, I want Queries I actually used to be added to History, so that History isn't filled with half-typed prefixes.
10. As a user, I want Ctrl+L to focus the Query field from anywhere, so that I can start a new search quickly.
11. As a user, I want a malformed Query (e.g. an unbalanced parenthesis or a bad `size:` value) to show an inline error and keep the previous Hits, so that a typo doesn't blank the list.

### Filter chips

12. As a user, I want chips for Type, Size, Modified and Ext, so that I can filter without knowing the syntax.
13. As a user, I want "+ filter" to add chips for Created, Path, Regex, Case and Fold, so that rarer filters don't clutter the toolbar.
14. As a user, I want setting a chip to write the matching modifier into the Query, so that the Query always shows what is being searched.
15. As a user, I want typing a modifier to light up its chip with that value, so that chips and Query never disagree.
16. As a user, I want clearing a chip to remove its modifier from the Query without touching the rest, so that my other terms survive.
17. As a user, I want a modifier a chip can't represent (e.g. inside an `OR` group, or negated) to show that chip as "custom", so that the chip never misrepresents the Query.
18. As a user, I want editing a "custom" chip to tell me it is edited in the Query, so that I don't lose a complex expression by accident.
19. As a user, I want chip edits to keep my cursor position and the rest of the Query text stable, so that chips and typing can be mixed freely.

### Results

20. As a user, I want Hits in Ranked order by default (exact name, then prefix, then substring, ties broken by path), so that the most likely file is at the top.
21. As a user, I want clicking a column header to switch to a plain sort on that column, and clicking again to reverse it, so that I can sort by Size, Modified, Name or Path.
22. As a user, I want a way back to Ranked order after a column sort, so that I can return to the default.
23. As a user, I want Details columns Name (with icon), Path, Size, Modified, and Source only when more than one Source is active, so that the table is compact by default.
24. As a user, I want to add optional columns Created, Ext, Type and Flags, so that I can see more when I need it.
25. As a user, I want the matched text highlighted in Name and Path, so that I see why each Hit matched.
26. As a user of a Database with a Transform, I want Hits that matched only through their Folded name to carry a ≈ marker with the Folded name in a tooltip, so that I understand surprising matches.
27. As a user with Remap rules, I want the Path column to show the remapped path, with the Published path in a tooltip, so that I see paths as they exist on my machine.
28. As a user, I want Hits from all active Sources merged into one list, so that I don't search each Source separately.
29. As a user, I want the same file from two Sources to stay as two Hits, each with its own Source, so that Sources are never silently merged.
30. As a user, I want the result list virtualised, so that a million Hits scroll smoothly.

### Streaming mode

31. As a user whose Server search takes longer than the threshold, I want Hits to start appearing as they are found, so that I'm not stuck with an empty list.
32. As a user in Streaming mode, I want new Hits inserted at their sorted position, so that the order is right at every moment.
33. As a user reading or having selected a row during Streaming mode, I want that row to stay where it is on screen, so that the list doesn't jump under me.
34. As a user, I want a "↑ N new above" pill when Hits are inserted above my view, and clicking it should jump to the top, so that I know more arrived and can go see them.
35. As a user, I want the status bar to show Streaming progress and a Cancel button, so that I can stop a long search.
36. As a user, I want Esc in the results (or in the Query field during a Stream) to cancel the Stream, so that I can stop it from the keyboard.
37. As a user, I want a cancelled Stream to keep the Hits received so far and to be marked incomplete, so that partial results are still useful but not mistaken for complete ones.
38. As a user, I want a Query that only narrows a complete previous result to be filtered on the client without a new Server search, so that refining is instant.
39. As a user, I want narrowing on the client to be skipped when the previous result was capped or incomplete, so that I never miss Hits.

### Status bar

40. As a user, I want the Hit count and the time taken, so that I know how big and how fast the result was.
41. As a user, I want "1M+ — refine your Query" when the Hit cap is reached, so that I know the list is not complete.
42. As a user, I want the selection count and the total size of the selection, so that I know what I'm about to act on.
43. As a user, I want a warning like "1 Source unreachable — showing Synced index from 2 h ago", also shown as an icon in the sidebar, so that I know when results may be stale or missing.

### Start panel

44. As a user, I want the Start panel shown when the Query is empty, with recent History, Saved searches, a syntax cheat sheet and Source status, so that an empty window is still useful.
45. As a user, I want clicking a History or Saved search item in the Start panel to run it, so that I can get back to a search in one click.
46. As a new user, I want the syntax cheat sheet in the Start panel, so that I can discover modifiers.
47. As a user, I want clearing the Query to bring back the Start panel, so that I can always start over.

### Sidebar and Sources

48. As a user, I want a collapsible sidebar (Ctrl+B) listing each Server with its Databases and my local Databases, so that I can see and choose where I'm searching.
49. As a user, I want a checkbox on every Source row, so that I can include or exclude a Source or Database from the search.
50. As a user, I want unchecking a Source to remove its Hits immediately and checking it to re-run the search for it, so that the list always matches the checked Sources.
51. As a user, I want each row to show health and "last synced", so that I know which Sources are live, stale or unreachable.
52. As a user, I want Update progress shown on a Database row while it is being updated, so that I know fresh results are coming.
53. As a user, I want an "Index updated" event to refresh results for that Database, so that the window doesn't show an old Index version for long.
54. As a native user, I want each Server's ⋯ menu to hold its User menu (API tokens, account Saved searches, sign out), so that native and web expose the same account actions.
55. As a user, I want Saved searches listed below the Sources, so that they are one click away.
56. As a user, I want ☆ or Ctrl+S to save the current Query with its view settings as a Saved search, locally or in my Server account, so that I can return to it.
57. As a user, I want a Saved search to restore its Query, chips, sort, view and Preview pane state, so that it looks the way I saved it.

### Views

58. As a user, I want a Details | List | Thumbnails switcher (Ctrl+1/2/3), so that I can pick the right density for what I'm looking for.
59. As a user in Thumbnails view, I want a size slider, so that I can trade density against detail.
60. As a user, I want the view, column choice and Preview pane state remembered per Database or Saved search, so that a photo Database opens in Thumbnails and a code Database in Details.

### Selection and Action bar

61. As a user, I want the Action bar to appear while Hits are selected, with Open, Open folder, Copy path and Open with ▸ on native, and Download and a `locate64://` link on the web, so that common actions are one click away.
62. As a user, I want the same actions in the context menu (right-click, Shift+F10 or the Menu key), so that I can use whichever I prefer.
63. As a user, I want file actions greyed out with an explanatory tooltip when no Remap rule reaches a local path, so that I know why I can't open a remote Hit.
64. As a user, I want Copy path to always work, copying the remapped path when there is one, so that I can paste a path anywhere.
65. As a user, I want multi-selection (Shift/Ctrl-click, Shift+arrows, Ctrl+A), with actions applied to all selected Hits, so that I can copy many paths at once.
66. As a web user with the `content` Permission, I want Download in the Action bar, so that I can fetch a file from the Server.
67. As a web user without the `content` Permission, I want Download hidden or disabled with a reason, so that I don't hit an error.

### Preview pane

68. As a user, I want Space or a toolbar button to toggle a Preview pane on the right for the focused Hit, so that I can check a file without opening it.
69. As a user, I want the Preview pane resizable and its width remembered, so that it fits my screen.
70. As a user, I want the Preview pane to follow the focused Hit as I move through the results, so that I can flip through files quickly.

### Keyboard

71. As a keyboard user, I want ↓ in the Query field to move into the results and Esc in the results to return to the Query, so that I never need the mouse.
72. As a keyboard user, I want Enter to open, Ctrl+Enter to open the containing folder and Ctrl+C to copy the paths of the selected Hits, so that common actions are a key away.
73. As a macOS user, I want Cmd in place of Ctrl for every shortcut, so that the window follows platform conventions.
74. As a keyboard user, I want every action and panel reachable by keyboard with a visible focus, so that the window is usable without a mouse.

### Appearance

75. As a user, I want the window to follow the OS light/dark setting, with an override, so that it matches my desktop.
76. As a German-speaking user, I want the window in German (from the Fluent catalogs shared by GUI and web), so that I can use it in my language.
77. As a user, I want dense rows with filter chips rather than a card layout, so that I can see many Hits at once.

### Web-only

78. As a web user, I want a header with the Server name, the User menu (API tokens, account Saved searches, sign out) and a language picker, so that I can manage my session.
79. As a web user, I want a per-Database "search locally" toggle that shows the Export size before downloading, so that I decide whether a sync is worth it.
80. As a web user on a metered connection (`saveData` or a slow effective type), I want sync never to start automatically, so that I don't use up my data allowance.
81. As a web user with a Synced index, I want "search locally" to give as-you-type search like native, so that the web app is as fast as the GUI.
82. As a mobile web user, I want a Query field, a sideways-scrolling chip row and two-line rows (name + icon; path · size · date), so that results fit a phone screen.
83. As a mobile web user, I want Sources and Preview to open as sheets and the Action bar to stick to the bottom, so that everything is reachable with a thumb.

### Errors and edge cases

84. As a user, I want a Query with no Hits to say "No Hits" along with which Sources were searched, so that I can tell "nothing found" from "nothing searched".
85. As a user with every Source unchecked, I want the window to tell me no Source is selected, so that an empty list isn't a mystery.
86. As a user whose Server becomes unreachable mid-search, I want the Hits from other Sources to remain, plus a warning, so that one failing Source doesn't spoil the result.
87. As a user, I want results from a Synced index to keep working while its Server is offline, with "last synced" shown, so that I can still search.

## Implementation Decisions

- **One search-window model in `locate64-core`.** It is a new deep module that owns all search-window behaviour. Its interface is small: the client feeds it events and reads back a view state (or diffs of one). Slint (`locate64-gui`) and Svelte (`web/` through `locate64-wasm`) render that state and turn platform input into events. Neither UI decides ordering, chip state, enablement, status text or keyboard meaning on its own. This follows ADR-0001 (one core) and ADR-0002 (thin UIs).
- **Events in** (indicative, not final names): Query text changed, debounce elapsed, Enter pressed, chip set/cleared, column header clicked, sort reset, view switched, Source toggled, Source health changed, Index updated (from SSE), Update progress, Hits page received, Stream batch received, Stream trailer received, Stream failed, Cancel, selection changed, focus/scroll position changed, key pressed (as a platform-neutral key + modifiers), Preview toggled, save search, History requested.
- **View state out:** Query text and parse error, chip states (empty / value / custom), autocomplete suggestions, mode (Start panel / results), the visible window of rows (each Hit with its Source, remapped path, Published path, highlight ranges, ≈ marker and Folded name, Folder size where applicable), the sort (Ranked or column + direction), the anchor and the "N new above" count, the selection with count and total size, the status bar (Hit count or capped, time, Streaming progress, incomplete flag, Source warnings), Action bar items with enabled state and disabled reason, Preview target, sidebar Source rows (checked, health, last synced, Update progress), and the view settings to remember.
- **Side-effect requests out.** The model does not do I/O. It emits commands that the host executes and answers with events: run a local search, start or cancel a Server search, open, open folder, copy to clipboard, download, persist view settings, save a search, append to History. Debounce is modelled as a request to schedule a timer, and the host sends "debounce elapsed" back. Tests can then drive time without real clocks.
- **Debounce policy:** ~150 ms for local Databases and Synced indexes, and a typing pause or Enter for Server search. Each search carries a generation id, and results from an older generation are dropped.
- **Query ↔ chip sync** reuses the core Query parser. Chips are a projection of the parsed Query. A chip edit is a minimal text edit to the Query (insert, replace or remove one modifier term) that preserves the rest of the text. A modifier under `OR`, a negation or an unsupported position marks the chip "custom".
- **Sorting:** Ranked order is the default. A column click switches to a stable plain sort, and Size uses Folder size for directories (Folder size spec). The same comparator is used for paged results, Streaming insertion and client-side narrowing.
- **Streaming mode** (ADR-0005): batches are merged in sorted position. If the anchor row (the selected row, otherwise the top visible row) would shift, the model adjusts the scroll offset so it stays put, and counts the Hits inserted above it for the pill. Cancel closes the request (a host command) and marks the result incomplete.
- **Narrowing:** when the previous result is complete (not capped, not cancelled) and the new Query is provably a narrowing of it (the old Query's terms are a subset, ANDed with more), the model filters the Hits it holds and does not request a Server search. Otherwise it requests a new search.
- **Multi-Source merge:** Hits keep their Source identity and are never deduplicated across Sources. The Source column is visible only when more than one Source is checked.
- **Remap and enablement:** the model applies the client's Remap rules (first match wins, ADR-0006) to Published paths. File actions are enabled only when a rule maps the Hit to a local path, and on native, only when the host confirms the path exists (an existence check is a host command). Copy path is always enabled.
- **Persistence:** view settings (view, columns, sort, Preview state and width, thumbnail size) are keyed per Database or per Saved search and stored by the host. History and local Saved searches are stored locally. Account Saved searches go through the Server API.
- **Platform differences** are inputs to the model (native or web, macOS modifier mapping, `content` Permission, metered connection, phone layout), not forks in the UIs.
- **Localisation:** the view state carries Fluent message ids and arguments, not rendered strings, so GUI and web share catalogs (English and German at launch).
- **Existing API is unchanged.** The model consumes the existing `/api/v1` search (paged and NDJSON) and SSE events. No new Server endpoints are needed for the window itself, apart from what the Saved-search and Export-size features already define.

## Testing Decisions

- **One seam: the search-window model's public API in `locate64-core`.** Tests construct the model with fixture Sources (in-memory Indexes, plus scripted fake Server responses: paged, streamed in batches, capped, failing), send events, and assert on the view state and the emitted host commands. No tests go through Slint or Svelte. The UIs are thin renderers and are not tested in v1.
- **A good test** checks external behaviour only: events in, view state and commands out. It does not inspect internal sort buffers, chip parsing internals or how diffs are encoded. Time is driven by sending "debounce elapsed" events, never by real sleeps.
- **Cases to cover through the seam:**
  - typing → debounce request → local search command; Server search only on pause or Enter; stale generations ignored;
  - chip ↔ Query sync in both directions, including "custom" chips and edits that preserve unrelated text;
  - Ranked order vs column sort; Size sort mixing folders and files; reset to Ranked;
  - Streaming: batches inserted in sorted position, anchor stays fixed, "N new above" count, Cancel keeps partial Hits and marks the result incomplete, Esc cancels;
  - narrowing a complete result issues no Server search; narrowing a capped or cancelled result does;
  - multi-Source merge, the Source column's visibility, unchecking a Source removing its Hits, an unreachable Source producing a warning while other Hits stay;
  - Remap: remapped path and Published path, file actions disabled with a reason when nothing maps, Copy path always enabled;
  - status bar: counts, "1M+" cap, selection count and total (folders at their Folder size);
  - Start panel when the Query is empty; History and Saved-search round trip restoring view settings;
  - keyboard: each documented shortcut maps to the right command or state change, with Cmd on macOS;
  - malformed Query keeps the previous Hits and shows an error;
  - web inputs: metered connection never triggers a sync command; "search locally" shows the Export size before syncing; no `content` Permission disables Download.
- **Prior art:** the Folder size spec sets the core testing pattern (fixture tree → Index → Query → Hits through the core public API). The search-window tests build on it: fixture Sources → model → events → view state. The repo has no code yet.

## Out of Scope

- The Settings window (Databases, Roots, Transforms, Servers, Remap rules, schedules).
- Tabs or multiple searches per window.
- Preview renderers themselves (text, PDF, archive, media) and thumbnail generation. This spec only covers toggling, sizing and targeting the Preview pane.
- The native context-menu integrations (Explorer `IContextMenu`, Open with ▸ handler discovery, OS icons). The model only exposes the menu items and their enablement.
- Drag out to other apps.
- Live content search, Linux service menus and macOS Services (after v1).
- Full screen-reader support (best effort, not a v1 requirement).
- End-to-end UI tests for Slint or Svelte.
- New Server endpoints. The window uses the existing `/api/v1` search, SSE, Saved-search and Export APIs.

## Further Notes

- The model is the place to enforce "one search per window" and the generation id, so the UIs never race.
- The Streaming anchoring rule (selected row, else top visible row) needs the host to report the scroll position as events. Keep that event cheap, because it fires on every scroll.
- Folder size UI surfaces (`.scratch/folder-size/issues/12`) are delivered on top of this model.
- If the model's view state turns out too large to diff cheaply across the WASM boundary, consider a windowed row query (rows N..M) in place of pushing all rows. That is an interface tweak, not a new seam.
