# 06: Server search on pause or Enter, merged with local Hits

**What to build:** For Server Sources the model emits a Server-search command only on a typing pause or Enter, not per keystroke, and emits a cancel command for a superseded search. Paged `/api/v1` responses are consumed as events. Local Hits appear as you type; Server Hits join them when they arrive, in one merged list. Hits keep their Source identity and are never deduplicated across Sources. The Source column is shown only when more than one Source is checked.

**Blocked by:** 01; external prerequisite: the `/api/v1` paged Server search API must exist (tests use scripted fake responses)

**Status:** done

- [x] Server search is requested only on pause or Enter
- [x] A newer search cancels the older one; late pages of the old generation are dropped
- [x] Local and Server Hits merge into one ordered list
- [x] The same file from two Sources stays as two Hits
- [x] Source column visible only with more than one Source checked
- [x] A Server cap ("1M+") is reflected in the status bar

## Comments

- Implemented in the search-window model. Server search pause is 400 ms. Re-checking a Source does not re-run its search yet (ticket 09 owns "checking emits a search for it only"). The GUI does not execute Server commands yet (no Server Sources until search-window/16 pass 2).
