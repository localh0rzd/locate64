# 14: The browser's Back asks before it closes Settings with something pending

**What to build** (web only; decided by the user on 2026-12-25, question 2 of 11): leaving the Settings dialog with the browser's Back button, a phone's Back gesture or Forward behaves like Esc.

- [x] Nothing pending and no close under way: Settings closes at once, as today, in one Back.
- [x] Something pending (the footer reads **Save**), or a Save under way ("Saving, then closing…"): the dialog stays with everything typed in it, nothing is saved or dropped, and the close question comes, exactly as with Esc (`CloseRequested`). The model keeps deciding; no new rule in the web app.
- [x] Back while the question is on screen is **Keep editing**, like Esc.
- [x] After **Keep editing** the next Back asks again. After **Save** or **Discard** the search window is shown on its own entry, and one more Back does what it did before Settings was opened. Neither adds an entry to the Navigation history nor leaves the address on `settings` with the dialog closed.
- [x] The search window behind does not change while Back is undone: no Window state restored, no Query run, the dialog not redrawn anew, the focus and the caret stay.
- [x] Settings loaded at its own address (no search window entry below it) and left with Forward asks as well. Back from there leaves the page, which the page cannot ask about: unchanged.

**How:** a `popstate` cannot be refused, so the app goes back to the dialog's entry and then asks. Travel there with `history.forward()` / `back()`, never `pushState`: an entry pushed without a user gesture is skipped by Chrome's Back button, which would leave the web app on the next Back.

**Not included:** closing or reloading the tab, or Back out of the web app; the folder wizard, which is not pending work (see the spec's definition); the desktop.

**Status:** done

## Comments

- With a Save under way and only a store already sent left, Back closes at once: that is what Esc does (`close_requested`).
- Checked in headless Chromium with real Back presses (mouse button and browser navigation, desktop); Safari, Firefox and a phone's gesture were not tried.
- Accepted, very rare, both only able to leave the web app without asking: Settings loaded at its own address and left with Forward, when the browser restores the page from its back/forward cache on another entry; and a jump over several entries after the hash of `/settings` was edited by hand.
