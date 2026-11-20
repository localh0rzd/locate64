# 11: Streaming mode and local narrowing use the Folder sizes already received

**What to build:** When a Server search switches to Streaming mode, clients sort directory Hits by Size correctly as they arrive, using the Folder size each Hit carries. When the previous result was complete and a new Query only narrows it with `type:dir size:`, the client filters the Hits it already has by their received Folder sizes, with no server round trip.

**Blocked by:** 02 (`type:dir size:` filters folders by Folder size), 03 (Sorting by Size mixes folders and files), 09 (Server search returns Folder size from the User's Rule-set view)

**Status:** done

- [ ] Client-side sort by Size over streamed Hits mixes folders and files correctly as Hits arrive
- [ ] Narrowing a complete result with `type:dir size:…` happens locally with the received Folder sizes
- [ ] A capped (incomplete) result still goes back to the Server

## Comments

Done. Streamed Size sort already worked via the shared comparator from 03 (now tested ascending and descending). Local narrowing lives in `crates/locate64-core/src/search_window/narrow.rs` as the seed of search-window/08: it narrows only complete results whose new Query adds top-level ANDed `type:`/`size:` terms, and refuses after Index updates, health or Synced-index changes, refreshes in flight, dropped pages, and relative `modified:`/`created:` ranges. Name terms, `ext:`, dates and edited term values are left to search-window/08.
