# 18: Fixes from the desktop hand check of 2026-12-14

**What to build:** Put right what the first hand check of tickets 01–09, 12 and 13 on a real screen (off-screen GNOME + Xwayland) showed. Each point needs a test where one is possible.

**Blocked by:** 09

**Status:** ready-for-agent

- [ ] An Index written by another process (`locate64 update`, the nightly timer) is searched by the running window within a few seconds, also when the whole Update ran between two polls of the progress directory, and also for a Database that had no Index yet. Today the Hits stay old, or stay empty for a new Database, until the next announced Update or a restart (limitation noted in search-window/23). No extra disk writes; a cheap check of the Index files (identity, size, time) beside the existing poll is enough
- [ ] The star in the Query field and the "…" buttons in the Sources sidebar: the glyph is off-centre to the right and cut off at the button's edge, light and dark
- [ ] Light theme: disabled buttons (History, star, "Ranked order", "Copy as file") have a darker border than enabled ones, so they stand out most. They get the same or a fainter border
- [ ] Main window at its minimum size (454×152): the Query field shrinks to its icon, the Query cannot be seen, and the Name column is 0 wide. Query field and Name column keep a usable minimum width; either the minimum window size grows or the sidebar gives way
- [ ] Settings at its minimum size (640×420): the page title is cut ("Account: Your sign-in, API tokens and …"); it wraps
- [ ] Settings, "Web links" with nothing configured and no Server: the page is empty; it says what it is for and what is missing
- [ ] A Database marked "Keep a Synced index" while the window is open gets "Sync now" in its "…" menu at once, and loses it when unmarked; today only after a restart (the mark is read into the Source once, at start, `server.rs` `marked_for_sync`). Test at the model and the host
- [ ] Settings, General (History limit, thumbnail limits): a field being edited whose value changed in the config file is marked and offers "Use the file's value" / "Keep mine", as the Database fields do (08's spec says "a field"). Today the outside change is silently overwritten by Return
- [ ] Settings at 640×420: the two buttons of the "Changed in the file to…" row are stretched to the height of the wrapped text; they keep their natural height (below the text when it is narrow). The error strip above the page gets the normal padding to the window's edge
- [ ] The sign-in link dialog opens with about 60 px of empty space below its buttons (543×252 for a link that wraps once); it opens at its content's height, as the questions do

## Comments

- 2026-12-14, orchestrator: filed during the overnight run.
