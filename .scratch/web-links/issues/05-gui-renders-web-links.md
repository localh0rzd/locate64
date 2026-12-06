# 05: Desktop GUI renders Web links

**What to build:** Slint renders the globe on rows with a Web link, Open in browser and Copy link in the row menu, Preview and Action bar, and the Web links settings category. The host executes `OpenUrl` (OS default browser) and `CopyText` (the clipboard it already uses) and the Web links Server calls. See spec story 13.

**Blocked by:** 04, 02 (03 for own links)

**Status:** ready-for-agent

- [ ] Open in browser opens the address in the default browser (hand check)
- [ ] The settings category edits the Admin's links and a User's own

## Comments
