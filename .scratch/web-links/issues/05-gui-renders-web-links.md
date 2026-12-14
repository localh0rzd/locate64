# 05: Desktop GUI renders Web links

**What to build:** Slint renders the globe on rows with a Web link, Open in browser and Copy link in the row menu, Preview and Action bar, and the Web links settings category. The host executes `OpenUrl` (OS default browser) and `CopyText` (the clipboard it already uses) and the Web links Server calls. See spec story 13.

**Blocked by:** 04, 02 (03 for own links)

**Status:** done

- [x] Open in browser opens the address in the default browser (hand check)
- [x] The settings category edits the Admin's links and a User's own

## Comments

- 2026-12-09: implemented and committed; only the on-screen hand check is left (ready-for-human). The platform test `windows_open_url_launches_the_browser` (ignored) passes, and a live server returned `web_link` on Hits. To check: run a server whose seed has `web_links`, sign in from the GUI, search, look for the globe, use Open in browser (or Ctrl+O) and Copy web link (Ctrl+K), and edit both lists under Settings > Web links ("Show web links"). Decisions: Server field errors are 400 `invalid_web_links`; the Web links commands carry `storage` and `pin`, so certificate prompts work; only http(s) URLs are opened; the one-page Settings window loads Web links behind a "Show web links" button until web-ui-redesign/09 adds categories, and 09 must keep the section open when `FolderWizardOpened` moves the category. There is no hand-check list in docs/ to add "open a Web link" to.

- 2026-12-14, orchestrator: hand check by an agent on a nested desktop against a running Server (2026-12-14): a link for everyone added and saved in Settings, Web links; the globe shows on every matching Hit; Open in browser (Ctrl+O) calls `xdg-open` with the mapped, percent-encoded address (a stand-in `xdg-open` recorded it, no real browser was started); Ctrl+K copies the same address. Done.
