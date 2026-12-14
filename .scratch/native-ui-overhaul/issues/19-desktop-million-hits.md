# 19: The desktop window stays responsive with a million Hits

**What to build:** The desktop GUI asks the model for `SearchWindow::view()` after every event, so every event builds and clones a `Row` for every Hit. While a Server streams 1M Hits in batches of 1000 the UI thread is busy for minutes and the window does not repaint; afterwards every key press, scroll step and click pays the same price. The web UI has used `view_window()` (only the rows around the scroll position, with `rows_start` and `row_count`) since `51f7726`; the desktop does the same. Batches that arrive while the UI thread is busy are put together before the next view. Nothing the user sees changes otherwise. This closes the box "Virtualised results scroll smoothly at 1M Hits" of search-window/16.

**Blocked by:** 18

**Status:** done

- [x] The list, the Details table and the Thumbnails grid read rows through a model that knows `row_count` and holds only a window of rows; scrolling, also a jump to the end with the scrollbar, asks the model for the new window; no blank rows stay on screen
- [x] The event loop's work per event does not grow with the number of Hits: a test with 1M Hits from a Server, streamed in batches of 1000, bounds the number of rows built (not a wall-clock limit)
- [x] The order of rows (`row_order`) is not computed again for events that do not change the Hits or the sort, and a batch does not cost a full sort of everything already there
- [x] Arrow keys, Page Up/Down, Home/End, Shift ranges, Ctrl+A, type-ahead, "N new above", the context menu's row and the Preview work for rows outside the held window
- [x] Hand check: a million Server Hits stream in with the status bar counting up and the window usable, then wheel, scrollbar and keys scroll without stalls (time and memory noted in Comments)

## Comments

- 2026-12-14, orchestrator: found while measuring search-window/16's 1M box. Debug build, guest Server with 1,002,001 files, Query `file txt`: the status bar stood at "1000 Hits so far" for more than 4 minutes with the UI thread at 100 %, memory growing from 750 MB to 1.1 GB, then I stopped it. The Server had sent everything after about 100 s. Not measured with a release build. The 1M files can be made in `/dev/shm` in two seconds (`mknod` in 1000 folders of 1001) and deleted after the Update.

- 2026-12-14, orchestrator: built in four rounds, three of them reviewed; the fourth was checked by tests and on screen. Hand check with a release build (no LTO) and a guest Server holding 1,002,001 files, Query `file txt` (capped at 1M Hits): the stream takes 37 s with the status bar counting up, UI thread about 30 s CPU, memory 520 MB at the end; wheel, List/Details/Thumbnails and typing work meanwhile. Afterwards: wheel 70 ms CPU per click (the same as with 1000 Hits), Down 28 ms, Page Up/Down, Home and End 30 to 50 ms, scrollbar jump to the end without blank rows, Ctrl+A 0.29 s (625 MB; before the second round more than 12 s and 1.5 GB), a refined Query with 1M selected 2.5 s CPU in all. Debug builds scroll at about 300 ms per wheel click, also with 1000 Hits. Details at row 33, Thumbnails, back: the same place; seen once at the top in round three, the cause was not found, a guard was added and it did not come back. Page Up/Down, Home and End were missing in both UIs and are new; the scrolling of the focused Hit in the web UI is covered by component tests only. Known cost left: Shift ranges hold one key per Hit; the two Slint models are tested through a stand-in. Done.
