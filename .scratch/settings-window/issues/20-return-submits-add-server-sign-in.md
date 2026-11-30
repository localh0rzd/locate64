# 20: Return submits the add-Server sign-in

**What to build:** In Settings → Servers, pressing Return in the "Add a Server" Password field signs in, as clicking the Sign in button does.

**Blocked by:** 06

**Status:** ready-for-agent

Today the URL, User name and Password fields in `ui/settings.slint` are plain `LineEdit`s with no `accepted` handler, so Return does nothing and a keyboard user has to Tab to the button and press Space. Other password fields in Settings (Reset password, the add-User Password) already submit on Return.

- [ ] Return in the Password field does what the Sign in button does: calls `sign-in(url, user, password)` and clears the password field
- [ ] It does nothing while the button is disabled (`sign-in-enabled` false, e.g. a sign-in already in flight), so Return can't send a second request
- [ ] Return in the URL and User name fields moves focus to the next field (or also submits; the implementer picks one and says which in the comment)
- [ ] Checked by hand with the keyboard against a local Server

## Comments

- Filed from settings-window/16's tokens-and-sessions pass, where it was noticed while driving the window with the keyboard (2026-11-30).
