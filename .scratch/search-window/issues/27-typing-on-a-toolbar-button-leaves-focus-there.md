# 27: Typing a letter on a toolbar button leaves the focus on the button (web test fails)

**What to build:** Make the web test `web/tests/render.test.ts` "types a letter into the Query when the page's focus is on a toolbar button, and moves the focus there" pass again, or fix the behaviour it checks if that has really regressed.

- The test focuses the toolbar's List button and fires `keyDown` with `x`. It expects three things:
  1. The keydown is cancelled (the model typed the character, not the browser).
  2. The Query reads `x`.
  3. `document.activeElement` is the Query field.
- On this machine (Linux, 2026-12-05) the last `waitFor` fails: `activeElement` is still the List button.
- It fails on `2a047f8`, before search-window/24, 3 out of 3 runs. It is not caused by search-window/24 or content-access/15.
  - During search-window/24 the failure first looked flaky: 5 `render.test.ts` tests failed before a wasm rebuild, and 1 or 0 after it.
  - A clean run against the base commit, with the same `node_modules` and the same wasm, failed every time.
- The test last changed in `3ac9ae0` (search-window/21, keys decided in the model: `key_action` / `claims_key`).
- Unconfirmed lead: the neighbouring test "does not pull the Tab focus back when results arrive from a timer or a search page" wants the focus left where the User put it. A change for that case, or for search-window/21 or 25 (Alt+letter), may have stopped the host from moving the focus to the Query when the model types a character from a button.
- First find out whether the app really misbehaves: in a browser, put the focus on a toolbar button and type a letter. Then decide whether this is a test-timing problem (a missing tick or `runTimers`) or a real regression in the focus request.

**Blocked by:** none

**Status:** needs-triage

- [ ] The cause is found and recorded under `## Comments`: a test-timing problem or a real regression, with the commit that introduced it if it is a regression
- [ ] Typing a letter while a toolbar button has the focus types it into the Query and moves the focus to the Query, in the app and in the test
- [ ] Results arriving from a timer or a search page still don't pull the Tab focus back (the neighbouring test still passes)
- [ ] `render.test.ts` passes 3 runs in a row; the whole web vitest suite passes

## Comments

- 2026-12-05, orchestrator: filed after search-window/24. The second reviewer of that ticket ran the web suite twice on the change (1 failure each time, this test) and 3 times on a checkout of `2a047f8` (fails 3/3, same assertion).
