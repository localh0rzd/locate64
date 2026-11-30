# 21: Sign-in link in its own dialog

**What to build:** Decide whether the one-time sign-in link an Admin generates for a User shows in its own dialog window instead of the bordered box inside Settings, and build that if so.

**Blocked by:** 18

**Status:** done

The model (`settings_window/credentials.rs`) talks about "closing the link's dialog" (`AdminSignInLinkDismissed`). settings-window/16's pass rendered it as a bordered box right under the Server's title in the Settings window, with the URL, the expiry, Copy and Close. That works, but on a long Settings page the box can be scrolled out of view, and the link is shown only once.

Questions for triage:

- Is the in-window box acceptable as the final form? If yes, close this as `wontfix` and change the doc comment's "dialog" wording.
- If not: a separate Slint window (modal to Settings?) or a popup over the Settings window? The web host (settings-window/17) needs the same decision.

If built:

- [x] The link opens in a dialog as soon as the Server returns it, with the User's name, the URL, the expiry, Copy and Close
- [x] Closing the dialog sends `AdminSignInLinkDismissed`; choosing another User or requesting a new link replaces or closes it, as the model already does
- [x] Copy keeps working on X11 (the clipboard owner stays alive after the dialog closes)

## Triage (2026-11-30)

- Decided: a separate Slint window (a small dialog owned by the Settings window), not the in-window box and not a `PopupWindow`. It can't scroll out of view and survives the Settings page being scrolled. The in-window box goes away.
- The web host (settings-window/17) shows it as a modal dialog over Settings; note that in 17 when it is built.
- Checked by hand: generate a link for a User against a local Server, Copy, paste elsewhere after the dialog closed, Close.

## Comments

- Filed from settings-window/16's tokens-and-sessions pass (2026-11-30).

### Done 2026-11-30

- The link now shows in its own Slint window, `SignInLinkDialog`. It holds the User's name, the URL, the expiry note, Copy and Close. The bordered box in Settings is gone.
- `CredentialsRows::link_dialog` builds the dialog's data from the model, and `settings_app` shows, raises or hides the window to match it.
  - Close, or a window-manager close, sends `AdminSignInLinkDismissed`.
  - Closing Settings takes the dialog with it.
- The "Copied." note sits on its own line under the buttons, so Copy and Close do not move when it appears.
- Tests in `tests/settings_credentials_rows.rs` cover these cases:
  - which Server and User the dialog belongs to;
  - a new link replacing the old one;
  - choosing another User closing it;
  - the copy note;
  - no dialog when there is no link.
- Hand check against a local plain-HTTP Server, with the GUI on an isolated Xwayland driven by xdotool:
  - alice's link opened in its own window.
  - Requesting bob's link, and then alice's again, replaced the content.
  - Copy showed "Copied.".
  - After Close, pasting into the main search field gave the full URL, so the clipboard owner outlives the dialog.
  - A WM_DELETE_WINDOW sent to the dialog unmapped it.
  - Closing Settings removed the dialog.
- The dialog is a separate top-level window, not modal, and not set as a transient of Settings: Slint has no API to make one window the owner of another. Settings owns it in the code: closing Settings closes the dialog. With two Servers, it shows the first Server's link; the second Server's link appears once the first is dismissed.
