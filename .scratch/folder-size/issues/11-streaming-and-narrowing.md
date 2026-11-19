# 11: Streaming mode and local narrowing use the Folder sizes already received

**What to build:** When a Server search switches to Streaming mode, clients sort directory Hits by Size correctly as they arrive, using the Folder size each Hit carries. When the previous result was complete and a new Query only narrows it with `type:dir size:`, the client filters the Hits it already has by their received Folder sizes, with no server round trip.

**Blocked by:** 02 (`type:dir size:` filters folders by Folder size), 03 (Sorting by Size mixes folders and files), 09 (Server search returns Folder size from the User's Rule-set view)

**Status:** ready-for-agent

- [ ] Client-side sort by Size over streamed Hits mixes folders and files correctly as Hits arrive
- [ ] Narrowing a complete result with `type:dir size:…` happens locally with the received Folder sizes
- [ ] A capped (incomplete) result still goes back to the Server
