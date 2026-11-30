# 20: Return submits the add-Server sign-in

**What to build:** In Settings → Servers, pressing Return in the "Add a Server" Password field signs in, as clicking the Sign in button does.

**Blocked by:** 06

**Status:** done

Today the URL, User name and Password fields in `ui/settings.slint` are plain `LineEdit`s with no `accepted` handler, so Return does nothing and a keyboard user has to Tab to the button and press Space. Other password fields in Settings (Reset password, the add-User Password) already submit on Return.

- [x] Return in the Password field does what the Sign in button does: calls `sign-in(url, user, password)` and clears the password field
- [x] It does nothing while the button is disabled (`sign-in-enabled` false, e.g. a sign-in already in flight), so Return can't send a second request
- [x] Return in the URL and User name fields moves focus to the next field (or also submits; the implementer picks one and says which in the comment)
- [x] Checked by hand with the keyboard against a local Server

## Comments

- Filed from settings-window/16's tokens-and-sessions pass, where it was noticed while driving the window with the keyboard (2026-11-30).

### Done 2026-11-30

- Return in Password runs the Sign in button's action, `sign-in(url, user, password)`, and clears the field. It is guarded by the same `sign-in-enabled` flag that disables the button.
- Return in URL or User name moves focus to the next field and does not submit. A half-filled form is never sent.
- There is no automated test: the GUI crate has no Slint testing backend.
- Hand check against a local Server, with the GUI on an isolated Xwayland driven by xdotool:
  - Return moved focus URL → User name → Password.
  - Return in Password sent the sign-in and cleared the field.
  - The attempt ended in "Server unreachable" because the GUI does not trust the local Server's self-signed TLS certificate. That is unrelated to this ticket.
- The disabled case was not exercised by hand. The guard is the same flag the button's `enabled` reads.
