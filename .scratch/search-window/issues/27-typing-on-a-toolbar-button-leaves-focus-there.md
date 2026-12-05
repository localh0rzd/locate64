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

**Status:** done

- [x] The cause is found and recorded under `## Comments`: a test-timing problem or a real regression, with the commit that introduced it if it is a regression
- [ ] Typing a letter while a toolbar button has the focus types it into the Query and moves the focus to the Query, in the app and in the test
- [x] Results arriving from a timer or a search page still don't pull the Tab focus back (the neighbouring test still passes)
- [x] `render.test.ts` passes 3 runs in a row; the whole web vitest suite passes

## Comments

- 2026-12-05, orchestrator: filed after search-window/24. The second reviewer of that ticket ran the web suite twice on the change (1 failure each time, this test) and 3 times on a checkout of `2a047f8` (fails 3/3, same assertion).
- 2026-12-05, implementer (corrected after review): a test-timing problem, not a regression. `list.focus()` blurs the Query field, which sends `QueryBlurred` and so sets `blurView` in `Search.svelte`. The test fired the keydown with no task boundary in between, and the test's `onView` defers views via `queueMicrotask`, so the blur's view reached the page after the key's capture handler (`noteUserAction`) had set `userAction`. The `$effect` then ran twice. Run 1 (blur view) saw `blurView` and `userAction` both true, cleared both (`Search.svelte` lines 75-76) and returned. Run 2 (key view, Query reads `x`) saw `changed` false (the model's focus stays Query after the blur) and `userAction` false, and returned at line 79, so the focus stayed on the button. The blur's early return wiped the key's `userAction`. In the app `App.svelte:165` assigns the view synchronously, and the blur and the keydown are separate tasks (Tab-then-type, click-then-type), so the blur run uses up `blurView` first and the key's view moves the focus to the Query. Fix: the test now waits one task (`setTimeout 0`) after `list.focus()`, like the neighbouring Tab test; no production change. The test was added in `3ac9ae0` and no web file changed since, so it was order-sensitive from the start (it passed at times only with an older wasm); no regression. The app behaviour was established from the event-loop order in the code, not run in a browser: the second box (in the app) needs a by-hand browser check. `render.test.ts` passed 3 runs in a row; the whole web suite passed.
