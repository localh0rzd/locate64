# 01: Web search window: typed order, overlapping headers, jumping bands

**What to build:** The bug fixes found while prototyping. The Query field keeps the caret with each edit (`QueryChanged` then `CursorMoved`, counted in characters, not UTF-16 units), so fast typing no longer comes out reversed. The column headers shrink instead of running under the header buttons. The star's menu and the column menu open inside the window. The "no Hits" notice is overlaid instead of pushing the list down, and the status bar keeps its height. See spec stories 16, 18, 19.

**Blocked by:** none

**Status:** ready-for-agent

Already implemented in the working tree (uncommitted): `web/src/components/QueryBar.svelte`, `Results.svelte`, `web/src/app.css`, `web/tests/query-bar.test.ts`. What is left: a reviewer pass, a hand check in a real browser, and a commit. Leave out `web/package.json`'s `prototype` script and `web/src/prototype/`; they belong on the prototype branch.

- [x] jsdom: characters keep the typed order before any key comes up, including a character outside the BMP
- [ ] Hand check: fast typing, a long Query, a narrow window; no header overlap, no jump when the notice appears

## Comments
