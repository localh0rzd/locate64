# 02: Settings model: categories per viewer, and one way in

**What to build:** `SettingsCategory` and `SettingsView.categories` (ordered, with label and note ids) grouping the existing `SettingsSection`s as in the spec's mapping, filtered by viewer (Admin, User, Guest) and platform (native, web). `SettingsOpened { category }` and `CategoryChosen` select one; an unavailable category falls back to the first. In the search-window model, `MenuAction::Settings` (Tools menu, gear, Ctrl+, through the keyboard model) emits `OpenSettings { category: None }`; the User menu's "API tokens" becomes "Account…" and emits `OpenSettings { category: Some(Account) }`; a Guest's Sign in opens `SignIn`. English and German message ids. See spec stories 1, 3, 6, 8, 23.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Category list per viewer matches the spec's table on the web; native lists General, Indexed folders, Web links, Account (Servers), and Server per administered Server
- [ ] A request for a missing category opens the first
- [ ] The three entry points emit `OpenSettings`; "API tokens" is gone from the User menu
- [ ] No section is reachable from two categories

## Comments
